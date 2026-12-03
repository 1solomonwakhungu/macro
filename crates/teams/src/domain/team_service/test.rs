use std::{
    collections::{HashMap, HashSet},
    future::Future,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use channels::domain::{
    dm::{EnsureDms, EnsureDmsSummary},
    models::{
        AttachmentEntityReference, ChannelAttachmentType, ChannelParticipant, ChannelType,
        CreateChannelRequest, CreateChannelResponse, Sender,
    },
    ports::{ChannelAttachmentsPage, ChannelMessagesErr, ChannelMutationErr, ChannelService},
};
use entity_access::domain::models::{
    AdminTeamRole, EntityAccessReceipt, EntityType, MemberTeamRole, OwnerTeamRole,
    RequiredPermission,
};
use macro_event_broker::{EventBrokerError, MacroEvent, MacroEventBroker};
use macro_user_id::{email::Email, lowercased::Lowercase, user_id::MacroUserIdStr};
use models_pagination::{CreatedAt, Query};
use notification::domain::{
    models::{Notification, NotificationResult, request::SendNotificationRequest},
    service::{NotificationIngress, SendNotificationError},
};
use roles_and_permissions::domain::{
    model::{PermissionId, RoleId, UserRolesAndPermissionsError},
    port::UserRolesAndPermissionsService,
};

use super::invite_reminders::{InviteReminderReport, InviteReminderSender};
use crate::domain::{
    contacts_enqueuer::ContactsEnqueuer,
    crm_enqueuer::{CrmEnqueuer, NoOpCrmEnqueuer},
    events::TeamCreatedMetadata,
    team_analytics::{TeamAnalytics, TeamAnalyticsEvent},
    team_crm_settings_repo::NoOpTeamCrmSettingsRepository,
};

fn test_team_receipt<T: RequiredPermission>(
    team_id: uuid::Uuid,
    user_id: &MacroUserIdStr<'_>,
) -> EntityAccessReceipt<T> {
    EntityAccessReceipt::dangerously_assert_authenticated_user(
        user_id.clone().into_owned(),
        &team_id.to_string(),
        EntityType::Team,
    )
}

use super::*;
use crate::domain::{
    model::{
        AcceptedTeamInvite, DueInviteReminder, JoinTeamDirectlyError, PatchTeamRequest,
        PatchTeamUserRole, RemoveTeamInviteError, RemoveUserFromAllTeamsError,
        RemoveUserFromTeamError, SeatPlan, Team, TeamError, TeamInvite, TeamInviteDetails,
        TeamInviteLinkTeam, TeamInviteLinkToken, TeamInviteSnapshot, TeamMember, TeamPlan,
        TeamRole, TeamWithMembers, ToggleAutoJoinDomainError,
    },
    owned_entity_cleanup::ClearedTeam,
    team_repo::TeamRepository,
};

mod crm_member_access;
mod delete_team;
mod directory_changes;
mod invite_link;
mod team_agent;

use delete_team::{Journal, RecordingOwnedEntityCleanup, Step};

// Historical thresholds are regression fixtures, not membership policy.
const FORMER_IDEA_MEMBER_LIMIT: i32 = 3;

// -- Mock TeamRepository --

#[derive(Clone)]
struct MockTeamRepository {
    invites_to_return: Vec<TeamInvite<'static>>,
    team_name: String,
    mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>>,
    team_for_get_by_id: Option<Team>,
    enterprise: bool,
    enterprise_status_lookup_calls: Arc<Mutex<usize>>,
    fail_enterprise_status_lookup: bool,
    team_members: Vec<TeamMember<'static>>,
    accepted_invite: Option<AcceptedTeamInvite<'static>>,
    removed_member: Option<TeamMember<'static>>,
    removed_member_crm_access: bool,
    crm_access_changes: Arc<Mutex<Vec<(uuid::Uuid, String, String, bool)>>>,
    rolled_back_crm_access: Arc<Mutex<Vec<bool>>>,
    rollback_accept_calls: Arc<Mutex<usize>>,
    rollback_remove_calls: Arc<Mutex<usize>>,
    fail_rollback_accept: bool,
    fail_rollback_remove: bool,
    patch_team_user_role_calls: Arc<Mutex<Vec<(uuid::Uuid, String, TeamRole)>>>,
    fail_patch_team_user_role_at: Option<usize>,
    patch_team_name_calls: Arc<Mutex<Vec<(uuid::Uuid, Option<String>, Option<String>)>>>,
    fail_patch_team: bool,
    created_team: Team,
    create_team_calls: Arc<Mutex<Vec<(String, String)>>>,
    github_installation_move_calls: Arc<Mutex<Vec<(String, uuid::Uuid)>>>,
    fail_github_installation_move: bool,
    fail_invite_users_to_team: bool,
    invite_users_to_team_calls: Arc<Mutex<usize>>,
    new_invite_emails: Option<Vec<String>>,
    pending_team_invites: Vec<TeamInviteDetails>,
    invite_by_id: Option<TeamInvite<'static>>,
    delete_invite_calls: Arc<Mutex<Vec<(uuid::Uuid, uuid::Uuid)>>>,
    fail_delete_invite: bool,
    get_team_by_id_calls: Arc<Mutex<usize>>,
    team_id_for_domain: Option<uuid::Uuid>,
    team_plan: Option<TeamPlan>,
    seat_count: i32,
    add_user_to_team_result: Option<TeamMember<'static>>,
    add_user_to_team_calls: Arc<Mutex<usize>>,
    /// The `seat_included` flag of each `add_user_to_team` call.
    added_seat_included: Arc<Mutex<Vec<bool>>>,
    /// What `is_seat_included` answers for every member.
    seat_included: bool,
    /// The `seat_included` flag of each `rollback_remove_user_from_team` call.
    rolled_back_seat_included: Arc<Mutex<Vec<bool>>>,
    remove_user_calls: Arc<Mutex<usize>>,
    auto_join_toggle_calls: Arc<Mutex<Vec<uuid::Uuid>>>,
    created_auto_join_domains: Arc<Mutex<Vec<Option<String>>>>,
    auto_join_toggle_result: Option<String>,
    fail_auto_join_toggle: bool,
    allow_non_admin_invites: bool,
    caller_team_role: Option<TeamRole>,
    non_admin_invites_toggle_calls: Arc<Mutex<Vec<uuid::Uuid>>>,
    delete_team_calls: Arc<Mutex<Vec<uuid::Uuid>>>,
    fail_delete_team: bool,
    fail_get_all_team_members: bool,
    team_ids: Vec<uuid::Uuid>,
    reject_owner: bool,
    user_teams: Vec<Team>,
    /// What `get_user_teams` returns once `add_user_to_team` has run, to model
    /// a membership created concurrently.
    user_teams_after_add: Option<Vec<Team>>,
    journal: Journal,
    invite_link: Arc<Mutex<Option<TeamInviteLinkToken>>>,
    invite_link_creator: Arc<Mutex<Option<MacroUserIdStr<'static>>>>,
    invite_link_team: Option<TeamInviteLinkTeam>,
    /// What `claim_due_invite_reminders` hands out, once.
    due_invite_reminders: Arc<Mutex<Vec<DueInviteReminder>>>,
    /// What `get_user_display_name` returns for every user.
    user_display_name: Option<String>,
    fail_user_display_name: bool,
}

impl MockTeamRepository {
    fn new(
        invites: Vec<TeamInvite<'static>>,
        team_name: &str,
        mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>>,
    ) -> Self {
        Self {
            invites_to_return: invites,
            team_name: team_name.to_string(),
            mark_sent_calls,
            team_for_get_by_id: None,
            enterprise: false,
            enterprise_status_lookup_calls: Arc::new(Mutex::new(0)),
            fail_enterprise_status_lookup: false,
            team_members: Vec::new(),
            accepted_invite: None,
            removed_member: None,
            removed_member_crm_access: true,
            crm_access_changes: Arc::new(Mutex::new(Vec::new())),
            rolled_back_crm_access: Arc::new(Mutex::new(Vec::new())),
            rollback_accept_calls: Arc::new(Mutex::new(0)),
            rollback_remove_calls: Arc::new(Mutex::new(0)),
            fail_rollback_accept: false,
            fail_rollback_remove: false,
            patch_team_user_role_calls: Arc::new(Mutex::new(Vec::new())),
            fail_patch_team_user_role_at: None,
            patch_team_name_calls: Arc::new(Mutex::new(Vec::new())),
            fail_patch_team: false,
            created_team: Team::new(
                uuid::Uuid::from_u128(1000),
                "Created Team".to_string(),
                "CREATED_TEAM".to_string(),
                MacroUserIdStr::parse_from_str("macro|owner@example.com")
                    .unwrap()
                    .into_owned(),
                false,
                false,
            ),
            create_team_calls: Arc::new(Mutex::new(Vec::new())),
            github_installation_move_calls: Arc::new(Mutex::new(Vec::new())),
            fail_github_installation_move: false,
            fail_invite_users_to_team: false,
            invite_users_to_team_calls: Arc::new(Mutex::new(0)),
            new_invite_emails: None,
            pending_team_invites: Vec::new(),
            invite_by_id: None,
            delete_invite_calls: Arc::new(Mutex::new(Vec::new())),
            fail_delete_invite: false,
            get_team_by_id_calls: Arc::new(Mutex::new(0)),
            team_id_for_domain: None,
            team_plan: None,
            seat_count: 0,
            add_user_to_team_result: None,
            add_user_to_team_calls: Arc::new(Mutex::new(0)),
            added_seat_included: Arc::new(Mutex::new(Vec::new())),
            seat_included: false,
            rolled_back_seat_included: Arc::new(Mutex::new(Vec::new())),
            remove_user_calls: Arc::new(Mutex::new(0)),
            auto_join_toggle_calls: Arc::new(Mutex::new(Vec::new())),
            created_auto_join_domains: Arc::new(Mutex::new(Vec::new())),
            auto_join_toggle_result: Some("example.com".to_string()),
            fail_auto_join_toggle: false,
            allow_non_admin_invites: true,
            caller_team_role: Some(TeamRole::Member),
            non_admin_invites_toggle_calls: Arc::new(Mutex::new(Vec::new())),
            delete_team_calls: Arc::new(Mutex::new(Vec::new())),
            fail_delete_team: false,
            fail_get_all_team_members: false,
            team_ids: Vec::new(),
            reject_owner: false,
            user_teams: Vec::new(),
            user_teams_after_add: None,
            journal: Journal::default(),
            invite_link: Arc::new(Mutex::new(None)),
            invite_link_creator: Arc::new(Mutex::new(None)),
            invite_link_team: None,
            due_invite_reminders: Arc::new(Mutex::new(Vec::new())),
            user_display_name: Some("Olivia Owner".to_string()),
            fail_user_display_name: false,
        }
    }

    fn with_team(mut self, team: Team) -> Self {
        self.team_for_get_by_id = Some(team);
        self
    }

    fn with_enterprise(mut self, enterprise: bool) -> Self {
        self.enterprise = enterprise;
        self
    }

    fn with_team_members(mut self, members: Vec<TeamMember<'static>>) -> Self {
        self.team_members = members;
        self
    }

    fn with_allow_non_admin_invites(mut self, allow: bool) -> Self {
        self.allow_non_admin_invites = allow;
        self
    }

    fn with_caller_team_role(mut self, role: Option<TeamRole>) -> Self {
        self.caller_team_role = role;
        self
    }
}

impl TeamRepository for MockTeamRepository {
    async fn set_member_crm_access(
        &self,
        team_id: uuid::Uuid,
        actor: &MacroUserIdStr<'_>,
        target: &MacroUserIdStr<'_>,
        enabled: bool,
    ) -> Result<(), TeamError> {
        self.crm_access_changes.lock().unwrap().push((
            team_id,
            actor.to_string(),
            target.to_string(),
            enabled,
        ));
        Ok(())
    }

    fn is_seat_included(
        &self,
        _: &uuid::Uuid,
        _: &MacroUserIdStr<'_>,
    ) -> impl Future<Output = Result<bool, TeamError>> + Send {
        let seat_included = self.seat_included;
        async move { Ok(seat_included) }
    }

    fn get_team_enterprise_status(
        &self,
        _: &uuid::Uuid,
    ) -> impl Future<Output = Result<bool, TeamError>> + Send {
        *self.enterprise_status_lookup_calls.lock().unwrap() += 1;
        let enterprise = self.enterprise;
        let fail = self.fail_enterprise_status_lookup;
        async move {
            if fail {
                Err(TeamError::StorageLayerError(anyhow::anyhow!(
                    "enterprise status lookup failed"
                )))
            } else {
                Ok(enterprise)
            }
        }
    }

    fn get_team_owner(
        &self,
        _: &uuid::Uuid,
    ) -> impl Future<Output = Result<MacroUserIdStr<'static>, TeamError>> + Send {
        let owner_id = self
            .team_for_get_by_id
            .as_ref()
            .unwrap_or(&self.created_team)
            .owner_id()
            .to_string();
        async move {
            MacroUserIdStr::parse_from_str(&owner_id)
                .map(|owner| owner.into_owned())
                .map_err(|error| TeamError::StorageLayerError(error.into()))
        }
    }

    fn create_team(
        &self,
        _: &MacroUserIdStr<'_>,
        team_name: &str,
        team_slug: &str,
        _: SeatPlan,
        auto_join_domain: Option<&str>,
    ) -> impl Future<Output = Result<Team, CreateTeamError>> + Send {
        self.create_team_calls
            .lock()
            .unwrap()
            .push((team_name.to_string(), team_slug.to_string()));
        self.created_auto_join_domains
            .lock()
            .unwrap()
            .push(auto_join_domain.map(str::to_owned));
        let team = self.created_team.clone();
        async move { Ok(team) }
    }

    fn move_github_app_installation_to_team_if_exists(
        &self,
        user_id: &MacroUserIdStr<'_>,
        team_id: &uuid::Uuid,
    ) -> impl Future<Output = Result<(), CreateTeamError>> + Send {
        self.github_installation_move_calls
            .lock()
            .unwrap()
            .push((user_id.as_ref().to_string(), *team_id));
        let fail = self.fail_github_installation_move;
        async move {
            if fail {
                Err(CreateTeamError::StorageLayerError(anyhow::anyhow!(
                    "github installation move failed"
                )))
            } else {
                Ok(())
            }
        }
    }

    fn invite_users_to_team(
        &self,
        _: &uuid::Uuid,
        _: &MacroUserIdStr<'_>,
        _: non_empty::NonEmpty<&[Email<Lowercase<'_>>]>,
        _: bool,
    ) -> impl Future<Output = Result<Vec<TeamInvite<'_>>, InviteUsersToTeamError>> + Send {
        *self.invite_users_to_team_calls.lock().unwrap() += 1;
        let invites = self.invites_to_return.clone();
        let fail = self.fail_invite_users_to_team;
        async move {
            if fail {
                Err(InviteUsersToTeamError::StorageLayerError(anyhow::anyhow!(
                    "invite failed"
                )))
            } else {
                Ok(invites)
            }
        }
    }

    fn get_new_invites(
        &self,
        _: &uuid::Uuid,
        invites: non_empty::NonEmpty<&[Email<Lowercase<'_>>]>,
    ) -> impl Future<Output = Result<Vec<Email<Lowercase<'static>>>, InviteUsersToTeamError>> + Send
    {
        let invites = self.new_invite_emails.clone().unwrap_or_else(|| {
            invites
                .iter()
                .map(|email| email.as_ref().to_owned())
                .collect()
        });
        async move {
            Ok(invites
                .iter()
                .map(|email| {
                    Email::parse_from_str(email)
                        .expect("test emails should be valid")
                        .into_owned()
                        .lowercase()
                })
                .collect())
        }
    }

    fn mark_invites_sent(
        &self,
        invite_ids: &[uuid::Uuid],
    ) -> impl Future<Output = Result<(), TeamError>> + Send {
        self.mark_sent_calls
            .lock()
            .unwrap()
            .push(invite_ids.to_vec());
        async { Ok(()) }
    }

    fn claim_due_invite_reminders(
        &self,
        limit: i64,
    ) -> impl Future<Output = Result<Vec<DueInviteReminder>, TeamError>> + Send {
        let mut due = self.due_invite_reminders.lock().unwrap();
        let take = due.len().min(usize::try_from(limit).unwrap_or(0));
        let claimed: Vec<_> = due.drain(..take).collect();
        async move { Ok(claimed) }
    }

    fn remove_user_from_team(
        &self,
        _: &uuid::Uuid,
        _: &MacroUserIdStr<'_>,
    ) -> impl Future<Output = Result<RemovedTeamMember<'static>, RemoveUserFromTeamError>> + Send
    {
        *self.remove_user_calls.lock().unwrap() += 1;
        let reject_owner = self.reject_owner;
        let removed_member = self.removed_member.clone();
        let crm_access = self.removed_member_crm_access;
        async move {
            if reject_owner {
                Err(RemoveUserFromTeamError::CannotRemoveOwner)
            } else {
                removed_member
                    .map(|member| RemovedTeamMember { member, crm_access })
                    .ok_or(RemoveUserFromTeamError::UserNotInTeam)
            }
        }
    }

    fn get_team_invite_by_id(
        &self,
        _: &uuid::Uuid,
    ) -> impl Future<Output = Result<TeamInvite<'_>, TeamError>> + Send {
        // Accepting an invite reads it first; the invite being accepted
        // stands in when a test sets no other.
        let invite = self.invite_by_id.clone().or_else(|| {
            self.accepted_invite.as_ref().map(|accepted| TeamInvite {
                team_id: accepted.invite.team_id,
                team_invite_id: accepted.invite.id,
                email: accepted.invite.email.clone(),
                is_agent: accepted.invite.is_agent,
            })
        });
        async move { invite.ok_or(TeamError::TeamInviteDoesNotExist) }
    }

    fn delete_team_invite(
        &self,
        team_id: &uuid::Uuid,
        invite_id: &uuid::Uuid,
    ) -> impl Future<Output = Result<(), RemoveTeamInviteError>> + Send {
        self.delete_invite_calls
            .lock()
            .unwrap()
            .push((*team_id, *invite_id));
        let fail = self.fail_delete_invite;
        async move {
            if fail {
                Err(RemoveTeamInviteError::StorageLayerError(anyhow::anyhow!(
                    "invite deletion failed"
                )))
            } else {
                Ok(())
            }
        }
    }

    fn delete_team(
        &self,
        cleared: &ClearedTeam,
    ) -> impl Future<Output = Result<(), TeamError>> + Send {
        self.delete_team_calls
            .lock()
            .unwrap()
            .push(cleared.team_id());
        self.journal.record(Step::DeleteTeam {
            team_id: cleared.team_id(),
            bot_ids: cleared.bot_ids().to_vec(),
        });
        let fail = self.fail_delete_team;
        async move {
            if fail {
                Err(TeamError::StorageLayerError(anyhow::anyhow!(
                    "team deletion failed"
                )))
            } else {
                Ok(())
            }
        }
    }

    fn get_all_team_members(
        &self,
        _: &uuid::Uuid,
    ) -> impl Future<Output = Result<Vec<TeamMember<'_>>, TeamError>> + Send {
        let members = self.team_members.clone();
        let fail = self.fail_get_all_team_members;
        async move {
            if fail {
                Err(TeamError::StorageLayerError(anyhow::anyhow!(
                    "member lookup failed"
                )))
            } else {
                Ok(members)
            }
        }
    }

    fn accept_team_invite(
        &self,
        _: &uuid::Uuid,
        _: &MacroUserIdStr<'_>,
    ) -> impl Future<Output = Result<AcceptedTeamInvite<'static>, TeamError>> + Send {
        let accepted_invite = self.accepted_invite.clone();
        async move { accepted_invite.ok_or(TeamError::TeamInviteDoesNotExist) }
    }

    fn rollback_accept_team_invite(
        &self,
        _: &AcceptedTeamInvite<'_>,
    ) -> impl Future<Output = Result<(), TeamError>> + Send {
        *self.rollback_accept_calls.lock().unwrap() += 1;
        let fail = self.fail_rollback_accept;
        async move {
            if fail {
                Err(TeamError::StorageLayerError(anyhow::anyhow!(
                    "rollback failed"
                )))
            } else {
                Ok(())
            }
        }
    }

    fn rollback_remove_user_from_team(
        &self,
        removed_member: &RemovedTeamMember<'_>,
        seat_included: bool,
    ) -> impl Future<Output = Result<(), TeamError>> + Send {
        *self.rollback_remove_calls.lock().unwrap() += 1;
        self.rolled_back_crm_access
            .lock()
            .unwrap()
            .push(removed_member.crm_access);
        self.rolled_back_seat_included
            .lock()
            .unwrap()
            .push(seat_included);
        let fail = self.fail_rollback_remove;
        async move {
            if fail {
                Err(TeamError::StorageLayerError(anyhow::anyhow!(
                    "rollback failed"
                )))
            } else {
                Ok(())
            }
        }
    }

    fn is_user_member_of_team(
        &self,
        _: &MacroUserIdStr<'_>,
    ) -> impl Future<Output = Result<bool, TeamError>> + Send {
        async { Ok(true) }
    }

    fn get_team_members(
        &self,
        _: &uuid::Uuid,
    ) -> impl Future<Output = Result<Vec<TeamMember<'_>>, TeamError>> + Send {
        let members = self.team_members.clone();
        async move { Ok(members) }
    }

    fn bulk_is_member_of_other_team(
        &self,
        _: non_empty::NonEmpty<&[uuid::Uuid]>,
        _: non_empty::NonEmpty<&[MacroUserIdStr<'_>]>,
    ) -> impl Future<Output = Result<Vec<MacroUserIdStr<'_>>, TeamError>> + Send {
        async { unimplemented!() }
    }

    fn get_team_by_id(
        &self,
        _: &uuid::Uuid,
    ) -> impl Future<Output = Result<TeamWithMembers, TeamError>> + Send {
        *self.get_team_by_id_calls.lock().unwrap() += 1;
        let team = self.team_for_get_by_id.clone();
        let members = self.team_members.clone();
        async move {
            let team = team.ok_or(TeamError::TeamDoesNotExist)?;
            Ok(TeamWithMembers {
                crm_member_access: HashMap::new(),
                team,
                members,
            })
        }
    }

    fn get_user_teams(
        &self,
        _: &MacroUserIdStr<'_>,
    ) -> impl Future<Output = Result<Vec<Team>, TeamError>> + Send {
        let teams = match &self.user_teams_after_add {
            Some(teams) if *self.add_user_to_team_calls.lock().unwrap() > 0 => teams.clone(),
            _ => self.user_teams.clone(),
        };
        async move { Ok(teams) }
    }

    fn get_user_team_invites(
        &self,
        _: &MacroUserIdStr<'_>,
    ) -> impl Future<Output = Result<Vec<TeamInviteDetails>, TeamError>> + Send {
        async { unimplemented!() }
    }

    fn get_team_invites(
        &self,
        _: &uuid::Uuid,
    ) -> impl Future<Output = Result<Vec<TeamInviteDetails>, TeamError>> + Send {
        let invites = self.pending_team_invites.clone();
        async move { Ok(invites) }
    }

    fn get_team_name(
        &self,
        _: &uuid::Uuid,
    ) -> impl Future<Output = Result<String, TeamError>> + Send {
        let name = self.team_name.clone();
        async move { Ok(name) }
    }

    fn get_user_display_name(
        &self,
        _: &MacroUserIdStr<'_>,
    ) -> impl Future<Output = Result<Option<String>, TeamError>> + Send {
        let result = if self.fail_user_display_name {
            Err(TeamError::StorageLayerError(anyhow::anyhow!(
                "name lookup failed"
            )))
        } else {
            Ok(self.user_display_name.clone())
        };
        async move { result }
    }

    fn patch_team(
        &self,
        team_id: &uuid::Uuid,
        req: &PatchTeamRequest,
    ) -> impl Future<Output = Result<(), TeamError>> + Send {
        self.patch_team_name_calls.lock().unwrap().push((
            *team_id,
            req.name.clone(),
            req.slug.clone(),
        ));
        let fail = self.fail_patch_team;
        async move {
            if fail {
                Err(TeamError::StorageLayerError(anyhow::anyhow!(
                    "team patch failed"
                )))
            } else {
                Ok(())
            }
        }
    }

    fn get_team_role(
        &self,
        _: &uuid::Uuid,
        _: &MacroUserIdStr<'_>,
    ) -> impl Future<Output = Result<Option<TeamRole>, TeamError>> + Send {
        let role = self.caller_team_role;
        async move { Ok(role) }
    }

    fn get_team_member(
        &self,
        team_id: &uuid::Uuid,
        user_id: &MacroUserIdStr<'_>,
    ) -> impl Future<Output = Result<TeamMember<'_>, TeamError>> + Send {
        let member = self
            .team_members
            .iter()
            .find(|member| member.user_id.as_ref() == user_id.as_ref())
            .cloned();
        let team_id = *team_id;
        async move { member.ok_or(TeamError::TeamMemberNotFound(team_id)) }
    }

    fn patch_team_user_role(
        &self,
        team_id: &uuid::Uuid,
        user_id: &MacroUserIdStr<'_>,
        role: TeamRole,
    ) -> impl Future<Output = Result<(), TeamError>> + Send {
        let mut calls = self.patch_team_user_role_calls.lock().unwrap();
        calls.push((*team_id, user_id.as_ref().to_string(), role));
        let call_number = calls.len();
        let fail = self.fail_patch_team_user_role_at == Some(call_number);
        drop(calls);
        async move {
            if fail {
                Err(TeamError::StorageLayerError(anyhow::anyhow!(
                    "role patch failed"
                )))
            } else {
                Ok(())
            }
        }
    }

    fn get_team_seat_count(
        &self,
        _: &uuid::Uuid,
    ) -> impl Future<Output = Result<i32, TeamError>> + Send {
        let seat_count = self.seat_count;
        async move { Ok(seat_count) }
    }

    fn get_team_plan(
        &self,
        _: &uuid::Uuid,
    ) -> impl Future<Output = Result<Option<TeamPlan>, TeamError>> + Send {
        let team_plan = self.team_plan;
        async move { Ok(team_plan) }
    }

    fn patch_team_plan(
        &self,
        _: &uuid::Uuid,
        _: TeamPlan,
    ) -> impl Future<Output = Result<(), TeamError>> + Send {
        async { unimplemented!() }
    }

    fn toggle_auto_join_domain(
        &self,
        team_id: &uuid::Uuid,
    ) -> impl Future<Output = Result<Option<String>, ToggleAutoJoinDomainError>> + Send {
        self.auto_join_toggle_calls.lock().unwrap().push(*team_id);
        let result = self.auto_join_toggle_result.clone();
        let fail = self.fail_auto_join_toggle;
        async move {
            if fail {
                Err(ToggleAutoJoinDomainError::TeamError(
                    TeamError::StorageLayerError(anyhow::anyhow!("toggle failed")),
                ))
            } else {
                Ok(result)
            }
        }
    }

    fn get_team_allow_non_admin_invites(
        &self,
        _: &uuid::Uuid,
    ) -> impl Future<Output = Result<bool, TeamError>> + Send {
        let allow = self.allow_non_admin_invites;
        async move { Ok(allow) }
    }

    fn toggle_allow_non_admin_invites(
        &self,
        team_id: &uuid::Uuid,
    ) -> impl Future<Output = Result<bool, TeamError>> + Send {
        self.non_admin_invites_toggle_calls
            .lock()
            .unwrap()
            .push(*team_id);
        let toggled = !self.allow_non_admin_invites;
        async move { Ok(toggled) }
    }

    fn get_team_id_by_domain(
        &self,
        _: &MacroUserIdStr<'_>,
    ) -> impl Future<Output = Result<Option<uuid::Uuid>, TeamError>> + Send {
        let team_id = self.team_id_for_domain;
        async move { Ok(team_id) }
    }

    fn add_user_to_team(
        &self,
        _: &uuid::Uuid,
        _: &MacroUserIdStr<'_>,
        seat_included: bool,
    ) -> impl Future<Output = Result<Option<TeamMember<'static>>, TeamError>> + Send {
        *self.add_user_to_team_calls.lock().unwrap() += 1;
        self.added_seat_included.lock().unwrap().push(seat_included);
        let member = self.add_user_to_team_result.clone();
        async move { Ok(member) }
    }

    fn list_team_ids_after(
        &self,
        after_team_id: Option<uuid::Uuid>,
        limit: u32,
    ) -> impl Future<Output = Result<Vec<uuid::Uuid>, TeamError>> + Send {
        let mut team_ids = self
            .team_ids
            .iter()
            .copied()
            .filter(|team_id| after_team_id.is_none_or(|after| *team_id > after))
            .collect::<Vec<_>>();
        team_ids.sort();
        team_ids.truncate(limit as usize);
        async move { Ok(team_ids) }
    }

    fn get_team_invite_link(
        &self,
        _: &uuid::Uuid,
    ) -> impl Future<Output = Result<Option<TeamInviteLinkToken>, TeamError>> + Send {
        let token = *self.invite_link.lock().unwrap();
        async move { Ok(token) }
    }

    fn set_team_invite_link(
        &self,
        _: &uuid::Uuid,
        token: &TeamInviteLinkToken,
        created_by: &MacroUserIdStr<'_>,
    ) -> impl Future<Output = Result<(), TeamError>> + Send {
        *self.invite_link.lock().unwrap() = Some(*token);
        *self.invite_link_creator.lock().unwrap() = Some(created_by.clone().into_owned());
        async { Ok(()) }
    }

    fn get_team_invite_link_creator(
        &self,
        token: &TeamInviteLinkToken,
    ) -> impl Future<Output = Result<Option<MacroUserIdStr<'static>>, TeamError>> + Send {
        let creator = (*self.invite_link.lock().unwrap() == Some(*token))
            .then(|| self.invite_link_creator.lock().unwrap().clone())
            .flatten();
        async move { Ok(creator) }
    }

    fn delete_team_invite_link(
        &self,
        _: &uuid::Uuid,
    ) -> impl Future<Output = Result<(), TeamError>> + Send {
        *self.invite_link.lock().unwrap() = None;
        async { Ok(()) }
    }

    fn get_team_by_invite_link(
        &self,
        token: &TeamInviteLinkToken,
    ) -> impl Future<Output = Result<Option<TeamInviteLinkTeam>, TeamError>> + Send {
        let team = (*self.invite_link.lock().unwrap() == Some(*token))
            .then(|| self.invite_link_team.clone())
            .flatten();
        async move { Ok(team) }
    }
}

// -- Recording InviteRewarder --

#[derive(Debug, Default)]
pub(super) struct RecordingInviteRewarder {
    pub(super) events: Mutex<Vec<crate::domain::invite_rewards::InviteRewardEvent>>,
}

impl crate::domain::invite_rewards::InviteRewarder for RecordingInviteRewarder {
    fn reward_inviter(
        &self,
        event: crate::domain::invite_rewards::InviteRewardEvent,
    ) -> crate::domain::invite_rewards::InviteRewardFuture<'_> {
        self.events.lock().unwrap().push(event);
        Box::pin(async { Ok(()) })
    }
}

// -- Recording ChannelService --

#[derive(Clone)]
struct RecordedCreateChannelCall {
    actor: Sender,
    actor_org_id: Option<i64>,
    request: CreateChannelRequest,
}

#[derive(Clone, Default)]
struct RecordingChannelService {
    create_calls: Arc<Mutex<Vec<RecordedCreateChannelCall>>>,
    auto_join_calls: Arc<Mutex<Vec<(uuid::Uuid, String)>>>,
    leave_calls: Arc<Mutex<Vec<(uuid::Uuid, String)>>>,
    restore_calls: Arc<Mutex<Vec<(String, Vec<uuid::Uuid>)>>>,
    ensure_dms_calls: Arc<Mutex<Vec<EnsureDms>>>,
    ensure_dms_summary: EnsureDmsSummary,
    leave_channel_ids: Vec<uuid::Uuid>,
    fail_create: bool,
    fail_auto_join: bool,
    fail_leave: bool,
    fail_restore: bool,
    fail_ensure_dms: bool,
}

impl ChannelService for RecordingChannelService {
    async fn set_channel_picture(
        &self,
        _access: channels::domain::ports::ChannelPictureAccess,
        _picture_id: Option<uuid::Uuid>,
    ) -> Result<(), channels::domain::ports::ChannelMutationErr> {
        unimplemented!("picture mutation is not used by this fixture")
    }

    fn get_channel_attachments(
        &self,
        _channel_id: uuid::Uuid,
        _query: Query<uuid::Uuid, CreatedAt, ()>,
        _limit: u16,
        _attachment_type: Option<ChannelAttachmentType>,
    ) -> impl Future<Output = Result<ChannelAttachmentsPage, ChannelMessagesErr>> + Send {
        async move { unimplemented!("not needed for team service tests") }
    }

    fn get_channel_participants(
        &self,
        _channel_id: uuid::Uuid,
    ) -> impl Future<Output = Result<Vec<ChannelParticipant>, ChannelMessagesErr>> + Send {
        async move { unimplemented!("not needed for team service tests") }
    }

    fn get_attachment_references(
        &self,
        _entity_type: String,
        _entity_id: String,
        _user_id: String,
    ) -> impl Future<Output = Result<Vec<AttachmentEntityReference>, ChannelMessagesErr>> + Send
    {
        async move { unimplemented!("not needed for team service tests") }
    }

    async fn get_user_display_names(
        &self,
        _user_ids: Vec<MacroUserIdStr<'static>>,
    ) -> Result<std::collections::HashMap<MacroUserIdStr<'static>, String>, ChannelMessagesErr>
    {
        Ok(std::collections::HashMap::new())
    }

    fn create_channel(
        &self,
        actor: Sender,
        actor_org_id: Option<i64>,
        request: CreateChannelRequest,
    ) -> impl Future<Output = Result<CreateChannelResponse, ChannelMutationErr>> + Send {
        self.create_calls
            .lock()
            .unwrap()
            .push(RecordedCreateChannelCall {
                actor,
                actor_org_id,
                request,
            });
        let fail = self.fail_create;
        async move {
            if fail {
                Err(ChannelMutationErr::Repo(anyhow::anyhow!(
                    "create channel failed"
                )))
            } else {
                Ok(CreateChannelResponse {
                    id: uuid::Uuid::from_u128(3000).to_string(),
                })
            }
        }
    }

    fn auto_join_by_team_id(
        &self,
        team_id: &uuid::Uuid,
        user_id: &MacroUserIdStr<'_>,
    ) -> impl Future<Output = Result<(), ChannelMutationErr>> + Send {
        self.auto_join_calls
            .lock()
            .unwrap()
            .push((*team_id, user_id.as_ref().to_string()));
        let fail = self.fail_auto_join;
        async move {
            if fail {
                Err(ChannelMutationErr::Repo(anyhow::anyhow!(
                    "auto-join channels failed"
                )))
            } else {
                Ok(())
            }
        }
    }

    fn leave_by_team_id(
        &self,
        team_id: &uuid::Uuid,
        user_id: &MacroUserIdStr<'_>,
    ) -> impl Future<Output = Result<Vec<uuid::Uuid>, ChannelMutationErr>> + Send {
        self.leave_calls
            .lock()
            .unwrap()
            .push((*team_id, user_id.as_ref().to_string()));
        let channel_ids = self.leave_channel_ids.clone();
        let fail = self.fail_leave;
        async move {
            if fail {
                Err(ChannelMutationErr::Repo(anyhow::anyhow!(
                    "leave channels failed"
                )))
            } else {
                Ok(channel_ids)
            }
        }
    }

    fn restore_by_channel_ids(
        &self,
        user_id: &MacroUserIdStr<'_>,
        channel_ids: &[uuid::Uuid],
    ) -> impl Future<Output = Result<(), ChannelMutationErr>> + Send {
        self.restore_calls
            .lock()
            .unwrap()
            .push((user_id.as_ref().to_string(), channel_ids.to_vec()));
        let fail = self.fail_restore;
        async move {
            if fail {
                Err(ChannelMutationErr::Repo(anyhow::anyhow!(
                    "restore channels failed"
                )))
            } else {
                Ok(())
            }
        }
    }

    fn ensure_dms(
        &self,
        command: EnsureDms,
    ) -> impl Future<Output = Result<EnsureDmsSummary, ChannelMutationErr>> + Send {
        self.ensure_dms_calls.lock().unwrap().push(command);
        let summary = self.ensure_dms_summary;
        let fail = self.fail_ensure_dms;
        async move {
            if fail {
                Err(ChannelMutationErr::Repo(anyhow::anyhow!(
                    "ensure direct messages failed"
                )))
            } else {
                Ok(summary)
            }
        }
    }
}

// -- Mock UserRolesAndPermissionsService --

#[derive(Clone, Default)]
struct MockUserRolesAndPermissionsService {
    upsert_calls: Arc<Mutex<Vec<(String, Vec<RoleId>)>>>,
    remove_calls: Arc<Mutex<Vec<(String, Vec<RoleId>)>>>,
    roles: Arc<Mutex<HashSet<RoleId>>>,
    fail_upsert: bool,
    fail_remove: bool,
    fail_get_roles: bool,
    role_removal_pause: Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>,
}

impl UserRolesAndPermissionsService for MockUserRolesAndPermissionsService {
    fn get_user_roles(
        &self,
        _: &MacroUserIdStr<'_>,
    ) -> impl Future<Output = Result<HashSet<RoleId>, UserRolesAndPermissionsError>> + Send {
        let fail = self.fail_get_roles;
        let roles = self.roles.lock().unwrap().clone();
        async move {
            if fail {
                Err(UserRolesAndPermissionsError::StorageLayerError(
                    anyhow::anyhow!("get roles failed"),
                ))
            } else {
                Ok(roles)
            }
        }
    }

    fn get_user_permissions(
        &self,
        _: &MacroUserIdStr<'_>,
    ) -> impl Future<Output = Result<HashSet<PermissionId>, UserRolesAndPermissionsError>> + Send
    {
        async { unimplemented!() }
    }

    fn update_user_roles_and_permissions_for_subscription(
        &self,
        _: &MacroUserIdStr<'_>,
        _: roles_and_permissions::domain::model::SubscriptionStatus,
        _: roles_and_permissions::domain::model::ProductTier,
    ) -> impl Future<Output = Result<(), UserRolesAndPermissionsError>> + Send {
        async { unimplemented!() }
    }

    fn dangerous_upsert_roles_for_user(
        &self,
        user_id: &MacroUserIdStr<'_>,
        role_ids: non_empty::NonEmpty<&[RoleId]>,
    ) -> impl Future<Output = Result<(), UserRolesAndPermissionsError>> + Send {
        self.upsert_calls
            .lock()
            .unwrap()
            .push((user_id.as_ref().to_string(), role_ids.inner().to_vec()));
        let fail = self.fail_upsert;
        async move {
            if fail {
                Err(UserRolesAndPermissionsError::StorageLayerError(
                    anyhow::anyhow!("upsert roles failed"),
                ))
            } else {
                Ok(())
            }
        }
    }

    fn dangerous_remove_roles_from_user(
        &self,
        user_id: &MacroUserIdStr<'_>,
        role_ids: &non_empty::NonEmpty<&[RoleId]>,
    ) -> impl Future<Output = Result<(), UserRolesAndPermissionsError>> + Send {
        self.remove_calls
            .lock()
            .unwrap()
            .push((user_id.as_ref().to_string(), role_ids.inner().to_vec()));
        let fail = self.fail_remove;
        let pause = self.role_removal_pause.clone();
        async move {
            if let Some((entered, resume)) = pause {
                entered.notify_one();
                resume.notified().await;
            }
            if fail {
                Err(UserRolesAndPermissionsError::StorageLayerError(
                    anyhow::anyhow!("remove roles failed"),
                ))
            } else {
                Ok(())
            }
        }
    }
}

// -- Mock NotificationIngress --

/// A mock that fails on specific call indices (0-based).
/// For example, `fail_indices: {1}` means the second call will fail.
struct MockNotificationIngress {
    fail_indices: HashSet<usize>,
    call_count: AtomicUsize,
    /// Captured serialized snapshots of each request, in call order.
    recorded_requests: Mutex<Vec<serde_json::Value>>,
}

impl MockNotificationIngress {
    fn new(fail_indices: HashSet<usize>) -> Self {
        Self {
            fail_indices,
            call_count: AtomicUsize::new(0),
            recorded_requests: Mutex::new(Vec::new()),
        }
    }
}

impl NotificationIngress for MockNotificationIngress {
    fn send_notification<
        'a,
        T: Notification + Clone + 'static,
        U: serde::Serialize + Send + Sync + 'static,
    >(
        &'a self,
        req: SendNotificationRequest<'a, T, U>,
    ) -> impl Future<
        Output = Result<Option<NotificationResult<'a>>, rootcause::Report<SendNotificationError>>,
    > + Send {
        let index = self.call_count.fetch_add(1, Ordering::SeqCst);
        let should_fail = self.fail_indices.contains(&index);
        let snapshot = serde_json::to_value(&req).unwrap();
        self.recorded_requests.lock().unwrap().push(snapshot);
        async move {
            if should_fail {
                Err(rootcause::Report::new(SendNotificationError::Other))
            } else {
                Ok(None)
            }
        }
    }
}

// -- Mock TeamAnalytics --

#[derive(Clone)]
struct MockTeamAnalytics {
    events: Arc<Mutex<Vec<TeamAnalyticsEvent>>>,
    fail: bool,
}

impl MockTeamAnalytics {
    fn new(events: Arc<Mutex<Vec<TeamAnalyticsEvent>>>) -> Self {
        Self {
            events,
            fail: false,
        }
    }

    fn failing(events: Arc<Mutex<Vec<TeamAnalyticsEvent>>>) -> Self {
        Self { events, fail: true }
    }
}

impl TeamAnalytics for MockTeamAnalytics {
    type Err = String;

    fn track_team_event(
        &self,
        event: TeamAnalyticsEvent,
    ) -> impl Future<Output = Result<(), Self::Err>> + Send {
        self.events.lock().unwrap().push(event);
        let fail = self.fail;
        async move {
            if fail {
                Err("analytics failed".to_string())
            } else {
                Ok(())
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct PublishedTeamEvent {
    topic: &'static str,
    key: String,
    envelope: serde_json::Value,
}

#[derive(Clone, Default)]
struct RecordingEventBroker {
    events: Arc<Mutex<Vec<PublishedTeamEvent>>>,
    fail_scheduling: bool,
    journal: Journal,
}

impl RecordingEventBroker {
    fn failing() -> Self {
        Self {
            fail_scheduling: true,
            ..Self::default()
        }
    }

    fn events(&self) -> Vec<PublishedTeamEvent> {
        self.events.lock().unwrap().clone()
    }
}

impl MacroEventBroker for RecordingEventBroker {
    fn send_event<E: MacroEvent + ?Sized>(
        &self,
        event: &E,
    ) -> Result<tokio::task::JoinHandle<Result<(), EventBrokerError>>, EventBrokerError> {
        if self.fail_scheduling {
            return Err(EventBrokerError::Publish(
                "intentional scheduling failure".to_string(),
            ));
        }

        let published = PublishedTeamEvent {
            topic: event.topic(),
            key: event.key().to_string(),
            envelope: serde_json::to_value(event.event())?,
        };
        let event_type = published.envelope["event_type"]
            .as_str()
            .unwrap_or_default();
        self.journal.record(Step::Published(event_type.to_owned()));
        self.events.lock().unwrap().push(published);

        Ok(tokio::spawn(async { Ok(()) }))
    }
}

type ContactPair = (MacroUserIdStr<'static>, MacroUserIdStr<'static>);
type ContactBatches = Arc<Mutex<Vec<Vec<ContactPair>>>>;
/// One `directory_changed` call: (users, changed).
type DirectoryChange = (Vec<String>, Vec<String>);

#[derive(Clone, Default)]
struct RecordingContactsEnqueuer {
    batches: ContactBatches,
    directory_changes: Arc<Mutex<Vec<DirectoryChange>>>,
    fail: bool,
}

impl RecordingContactsEnqueuer {
    fn failing() -> Self {
        Self {
            fail: true,
            ..Default::default()
        }
    }
}

impl ContactsEnqueuer for RecordingContactsEnqueuer {
    type Err = &'static str;

    async fn enqueue_contact_connections(
        &self,
        connections: Vec<ContactPair>,
    ) -> Result<(), Self::Err> {
        self.batches.lock().unwrap().push(connections);
        if self.fail {
            Err("contacts enqueue failed")
        } else {
            Ok(())
        }
    }

    async fn directory_changed(
        &self,
        users: Vec<MacroUserIdStr<'static>>,
        changed: Vec<MacroUserIdStr<'static>>,
    ) -> Result<(), Self::Err> {
        let ids = |ids: Vec<MacroUserIdStr<'static>>| ids.iter().map(|id| id.to_string()).collect();
        self.directory_changes
            .lock()
            .unwrap()
            .push((ids(users), ids(changed)));
        if self.fail {
            Err("contacts enqueue failed")
        } else {
            Ok(())
        }
    }
}

// -- Helpers --

fn make_invite(email: &str, invite_id: uuid::Uuid, team_id: uuid::Uuid) -> TeamInvite<'static> {
    TeamInvite {
        is_agent: false,
        team_id,
        team_invite_id: invite_id,
        email: Email::parse_from_str(email)
            .unwrap()
            .into_owned()
            .lowercase(),
    }
}

fn make_team_member(team_id: uuid::Uuid, user_id: &str, role: TeamRole) -> TeamMember<'static> {
    TeamMember {
        team_id,
        user_id: MacroUserIdStr::parse_from_str(user_id)
            .unwrap()
            .into_owned(),
        role,
        plan: SeatPlan::Premium,
    }
}

fn contact_connection_set(connections: &[ContactPair]) -> HashSet<(String, String)> {
    connections
        .iter()
        .map(|(user_id, teammate_id)| {
            (
                user_id.as_ref().to_string(),
                teammate_id.as_ref().to_string(),
            )
        })
        .collect()
}

fn make_accepted_invite(
    team_id: uuid::Uuid,
    invite_id: uuid::Uuid,
    user_id: &MacroUserIdStr<'_>,
) -> AcceptedTeamInvite<'static> {
    AcceptedTeamInvite {
        member: TeamMember {
            team_id,
            user_id: user_id.clone().into_owned(),
            role: TeamRole::Member,
            plan: SeatPlan::Premium,
        },
        invite: TeamInviteSnapshot {
            id: invite_id,
            team_id,
            email: Email::parse_from_str(user_id.email_part().as_ref())
                .unwrap()
                .into_owned()
                .lowercase(),
            team_role: TeamRole::Member,
            invited_by: MacroUserIdStr::parse_from_str("macro|owner@example.com")
                .unwrap()
                .into_owned(),
            created_at: chrono::Utc::now(),
            last_sent_at: chrono::Utc::now(),
            is_agent: false,
        },
    }
}

fn make_enterprise_join_team_repository(
    team_id: uuid::Uuid,
    invite_id: uuid::Uuid,
    user_id: &MacroUserIdStr<'_>,
) -> MockTeamRepository {
    let mark_sent_calls = Arc::new(Mutex::new(Vec::new()));
    let mut team_repository =
        MockTeamRepository::new(Vec::new(), "Enterprise Team", mark_sent_calls)
            .with_enterprise(true);
    team_repository.accepted_invite = Some(make_accepted_invite(team_id, invite_id, user_id));
    team_repository
}

fn make_enterprise_domain_join_team_repository(
    team_id: uuid::Uuid,
    user_id: &MacroUserIdStr<'_>,
) -> MockTeamRepository {
    let mark_sent_calls = Arc::new(Mutex::new(Vec::new()));
    let member = TeamMember {
        team_id,
        user_id: user_id.clone().into_owned(),
        role: TeamRole::Member,
        plan: SeatPlan::Premium,
    };
    let mut team_repository =
        MockTeamRepository::new(Vec::new(), "Enterprise Team", mark_sent_calls)
            .with_enterprise(true);
    team_repository.team_id_for_domain = Some(team_id);
    team_repository.add_user_to_team_result = Some(member.clone());
    team_repository.removed_member = Some(member);
    team_repository
}

fn make_enterprise_remove_user_repository(
    team_id: uuid::Uuid,
    user_id: &MacroUserIdStr<'_>,
    role: TeamRole,
) -> MockTeamRepository {
    let mark_sent_calls = Arc::new(Mutex::new(Vec::new()));
    let owner_id = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let team = Team::new(
        team_id,
        "Enterprise Team".to_string(),
        "ENTERPRISE_TEAM".to_string(),
        owner_id.into_owned(),
        false,
        true,
    );
    let mut team_repository =
        MockTeamRepository::new(Vec::new(), "Enterprise Team", mark_sent_calls)
            .with_enterprise(true)
            .with_team(team);
    team_repository.removed_member = Some(TeamMember {
        team_id,
        user_id: user_id.clone().into_owned(),
        role,
        plan: SeatPlan::Premium,
    });
    team_repository
}

fn build_service(
    invites: Vec<TeamInvite<'static>>,
    fail_indices: HashSet<usize>,
    mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>>,
) -> (impl TeamService, Arc<MockNotificationIngress>) {
    let team_repo = MockTeamRepository::new(invites, "Test Team", mark_sent_calls);
    let notification_ingress = Arc::new(MockNotificationIngress::new(fail_indices));
    let service = TeamServiceImpl::new(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        notification_ingress.clone(),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    );
    (service, notification_ingress)
}

fn build_service_with_event_broker(
    team_repo: MockTeamRepository,
    event_broker: RecordingEventBroker,
) -> impl TeamService {
    TeamServiceImpl::new(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    )
    .with_event_broker(event_broker)
}

fn build_service_with_analytics(
    team_repo: MockTeamRepository,
    channels_repo: RecordingChannelService,
    roles_service: MockUserRolesAndPermissionsService,
    team_analytics: MockTeamAnalytics,
) -> impl TeamService {
    TeamServiceImpl::new_with_analytics(
        team_repo,
        channels_repo,
        roles_service,
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
        team_analytics,
    )
}

// -- Tests --

#[tokio::test]
async fn event_broker_can_be_replaced_and_is_preserved_by_service_reconstruction() {
    let team_id = uuid::Uuid::from_u128(6000);
    let event = TeamMacroEvent::created(TeamCreatedMetadata {
        team_id,
        name: "Event Team".to_string(),
        slug: "EVENT_TEAM".to_string(),
        owner: MacroUserIdStr::parse_from_str("macro|owner@example.com")
            .unwrap()
            .into_owned(),
        enterprise: false,
        paid: false,
        auto_join_domain: None,
    });
    let mark_sent_calls = Arc::new(Mutex::new(Vec::new()));
    let default_service = TeamServiceImpl::new(
        MockTeamRepository::new(Vec::new(), "Event Team", mark_sent_calls),
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    );

    default_service.publish_team_event(&event);

    let recording_broker = RecordingEventBroker::default();
    let service = default_service
        .with_event_broker(recording_broker.clone())
        .with_contacts_enqueuer(RecordingContactsEnqueuer::default());
    service.clone().publish_team_event(&event);

    let events = recording_broker.events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].topic, "macro.teams");
    assert_eq!(events[0].key, team_id.to_string());
    assert_eq!(events[0].envelope["event_type"], "team.created");
    assert_eq!(
        events[0].envelope["metadata"]["team_id"],
        team_id.to_string()
    );

    service
        .with_event_broker(RecordingEventBroker::failing())
        .publish_team_event(&event);

    let analytics_service = TeamServiceImpl::new_with_analytics(
        MockTeamRepository::new(Vec::new(), "Event Team", Arc::new(Mutex::new(Vec::new()))),
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
        MockTeamAnalytics::new(Arc::new(Mutex::new(Vec::new()))),
    );
    analytics_service.publish_team_event(&event);
}

#[tokio::test]
async fn team_event_create_publishes_actual_domain_and_billing_flags() {
    let owner = MacroUserIdStr::parse_from_str("macro|owner@corporate.test").unwrap();
    let team_id = uuid::Uuid::from_u128(6100);
    let mut team_repository = MockTeamRepository::new(
        Vec::new(),
        "Enterprise Team",
        Arc::new(Mutex::new(Vec::new())),
    );
    team_repository.created_team = Team::new(
        team_id,
        "Enterprise Team".to_string(),
        "ENTERPRISE_TEAM".to_string(),
        owner.clone().into_owned(),
        false,
        true,
    );
    let event_broker = RecordingEventBroker::default();
    let service = build_service_with_event_broker(team_repository, event_broker.clone());

    service
        .create_team(&owner, "Enterprise Team", true)
        .await
        .unwrap();

    let events = event_broker.events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].envelope["event_type"], "team.created");
    let metadata = &events[0].envelope["metadata"];
    assert_eq!(metadata["team_id"], team_id.to_string());
    assert_eq!(metadata["enterprise"], true);
    assert_eq!(metadata["paid"], false);
    // The owner's own work domain, stored with the team.
    assert_eq!(metadata["auto_join_domain"], "corporate.test");
}

#[tokio::test]
async fn team_event_create_generic_domain_is_unpaid_without_auto_join() {
    let owner = MacroUserIdStr::parse_from_str("macro|owner@gmail.com").unwrap();
    let team_repository = MockTeamRepository::new(
        Vec::new(),
        "Personal Team",
        Arc::new(Mutex::new(Vec::new())),
    );
    let event_broker = RecordingEventBroker::default();
    let service = build_service_with_event_broker(team_repository, event_broker.clone());

    service
        .create_team(&owner, "Personal Team", true)
        .await
        .unwrap();

    let events = event_broker.events();
    assert_eq!(events.len(), 1);
    let metadata = &events[0].envelope["metadata"];
    assert_eq!(metadata["enterprise"], false);
    assert_eq!(metadata["paid"], false);
    assert!(metadata["auto_join_domain"].is_null());
}

#[tokio::test]
async fn team_event_create_failure_emits_nothing_and_broker_failure_is_swallowed() {
    let owner = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let mut team_repository =
        MockTeamRepository::new(Vec::new(), "Failed Team", Arc::new(Mutex::new(Vec::new())));
    team_repository.fail_github_installation_move = true;
    let event_broker = RecordingEventBroker::default();
    let service = build_service_with_event_broker(team_repository, event_broker.clone());

    assert!(
        service
            .create_team(&owner, "Failed Team", true)
            .await
            .is_err()
    );
    assert!(event_broker.events().is_empty());

    let team_repository = MockTeamRepository::new(
        Vec::new(),
        "Successful Team",
        Arc::new(Mutex::new(Vec::new())),
    );
    let service = build_service_with_event_broker(team_repository, RecordingEventBroker::failing());
    assert!(
        service
            .create_team(&owner, "Successful Team", true)
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn invite_team_event_is_published_only_for_new_lowercase_email() {
    let team_id = uuid::Uuid::from_u128(6110);
    let new_invite_id = uuid::Uuid::from_u128(6111);
    let existing_invite_id = uuid::Uuid::from_u128(6112);
    let inviter = MacroUserIdStr::parse_from_str("macro|admin@example.com").unwrap();
    let mut team_repository = MockTeamRepository::new(
        vec![
            make_invite("new@example.com", new_invite_id, team_id),
            make_invite("existing@example.com", existing_invite_id, team_id),
        ],
        "Invite Team",
        Arc::new(Mutex::new(Vec::new())),
    );
    team_repository.new_invite_emails = Some(vec!["new@example.com".to_string()]);
    let event_broker = RecordingEventBroker::default();
    let service = build_service_with_event_broker(team_repository, event_broker.clone());
    let emails = vec![
        Email::parse_from_str("NEW@EXAMPLE.COM")
            .unwrap()
            .lowercase(),
        Email::parse_from_str("existing@example.com")
            .unwrap()
            .lowercase(),
    ];

    service
        .invite_users_to_team(
            test_team_receipt::<MemberTeamRole>(team_id, &inviter),
            non_empty::NonEmpty::new(emails.as_slice()).unwrap(),
            false,
        )
        .await
        .unwrap();

    let events = event_broker.events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].envelope["event_type"], "team.invite_created");
    let metadata = &events[0].envelope["metadata"];
    assert_eq!(metadata["invite_id"], new_invite_id.to_string());
    assert_eq!(metadata["email"], "new@example.com");
    assert_eq!(metadata["invited_by"], inviter.as_ref());
    assert_eq!(metadata["team_name"], "Invite Team");
}

#[tokio::test]
async fn invite_team_event_repository_failure_emits_nothing_and_broker_failure_is_swallowed() {
    let team_id = uuid::Uuid::from_u128(6115);
    let invite_id = uuid::Uuid::from_u128(6116);
    let inviter = MacroUserIdStr::parse_from_str("macro|admin@example.com").unwrap();
    let email = Email::parse_from_str("member@example.com")
        .unwrap()
        .lowercase();
    let emails = [email];
    let mut team_repository = MockTeamRepository::new(
        vec![make_invite("member@example.com", invite_id, team_id)],
        "Invite Team",
        Arc::new(Mutex::new(Vec::new())),
    );
    team_repository.fail_invite_users_to_team = true;
    let event_broker = RecordingEventBroker::default();
    let service = build_service_with_event_broker(team_repository, event_broker.clone());

    assert!(
        service
            .invite_users_to_team(
                test_team_receipt::<MemberTeamRole>(team_id, &inviter),
                non_empty::NonEmpty::new(emails.as_slice()).unwrap(),
                false,
            )
            .await
            .is_err()
    );
    assert!(event_broker.events().is_empty());

    let team_repository = MockTeamRepository::new(
        vec![make_invite("member@example.com", invite_id, team_id)],
        "Invite Team",
        Arc::new(Mutex::new(Vec::new())),
    );
    let service = build_service_with_event_broker(team_repository, RecordingEventBroker::failing());
    assert!(
        service
            .invite_users_to_team(
                test_team_receipt::<MemberTeamRole>(team_id, &inviter),
                non_empty::NonEmpty::new(emails.as_slice()).unwrap(),
                false,
            )
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn invite_team_event_rejected_and_revoked_payloads_follow_successful_deletion() {
    let team_id = uuid::Uuid::from_u128(6120);
    let invite_id = uuid::Uuid::from_u128(6121);
    let invite = make_invite("member@example.com", invite_id, team_id);
    let recipient = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let mut team_repository =
        MockTeamRepository::new(Vec::new(), "Invite Team", Arc::new(Mutex::new(Vec::new())));
    team_repository.invite_by_id = Some(invite.clone());
    let event_broker = RecordingEventBroker::default();
    let service = build_service_with_event_broker(team_repository, event_broker.clone());

    service
        .reject_invitation(&recipient, &invite_id)
        .await
        .unwrap();

    let events = event_broker.events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].envelope["event_type"], "team.invite_rejected");
    assert_eq!(
        events[0].envelope["metadata"]["email"],
        "member@example.com"
    );
    assert_eq!(
        events[0].envelope["metadata"]["actor_user_id"],
        recipient.as_ref()
    );

    let admin = MacroUserIdStr::parse_from_str("macro|admin@example.com").unwrap();
    let mut team_repository =
        MockTeamRepository::new(Vec::new(), "Invite Team", Arc::new(Mutex::new(Vec::new())));
    team_repository.invite_by_id = Some(invite);
    let event_broker = RecordingEventBroker::default();
    let service = build_service_with_event_broker(team_repository, event_broker.clone());

    service
        .delete_team_invite(
            test_team_receipt::<AdminTeamRole>(team_id, &admin),
            &invite_id,
        )
        .await
        .unwrap();

    let events = event_broker.events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].envelope["event_type"], "team.invite_revoked");
    assert_eq!(
        events[0].envelope["metadata"]["actor_user_id"],
        admin.as_ref()
    );
}

#[tokio::test]
async fn invite_team_event_deletion_failure_emits_nothing() {
    let team_id = uuid::Uuid::from_u128(6130);
    let invite_id = uuid::Uuid::from_u128(6131);
    let admin = MacroUserIdStr::parse_from_str("macro|admin@example.com").unwrap();
    let mut team_repository =
        MockTeamRepository::new(Vec::new(), "Invite Team", Arc::new(Mutex::new(Vec::new())));
    team_repository.invite_by_id = Some(make_invite("member@example.com", invite_id, team_id));
    team_repository.fail_delete_invite = true;
    let event_broker = RecordingEventBroker::default();
    let service = build_service_with_event_broker(team_repository, event_broker.clone());

    assert!(
        service
            .delete_team_invite(
                test_team_receipt::<AdminTeamRole>(team_id, &admin),
                &invite_id,
            )
            .await
            .is_err()
    );
    assert!(event_broker.events().is_empty());
}

#[tokio::test]
async fn create_team_sets_slug_from_name_or_uses_default() {
    let owner = MacroUserIdStr::parse_from_str("macro|creator@example.com").unwrap();

    for (team_name, expected_slug) in [
        ("Product Engineering", "PRODUCT_ENGINEERING"),
        ("Team 42", "MACRO"),
    ] {
        let team_repository =
            MockTeamRepository::new(Vec::new(), team_name, Arc::new(Mutex::new(Vec::new())));
        let create_team_calls = team_repository.create_team_calls.clone();
        let service = TeamServiceImpl::new(
            team_repository,
            RecordingChannelService::default(),
            MockUserRolesAndPermissionsService::default(),
            Arc::new(MockNotificationIngress::new(HashSet::new())),
            NoOpCrmEnqueuer,
            NoOpTeamCrmSettingsRepository,
        );

        service.create_team(&owner, team_name, true).await.unwrap();

        assert_eq!(
            *create_team_calls.lock().unwrap(),
            vec![(team_name.to_string(), expected_slug.to_string())]
        );
    }
}

#[tokio::test]
async fn create_team_creates_default_team_channel() {
    let owner = MacroUserIdStr::parse_from_str("macro|creator@example.com").unwrap();
    let team_id = uuid::Uuid::from_u128(2000);
    let team = Team::new(
        team_id,
        "Persisted Team Name".to_string(),
        "PERSISTED_TEAM_NAME".to_string(),
        owner.clone().into_owned(),
        false,
        false,
    );
    let mut team_repository = MockTeamRepository::new(
        Vec::new(),
        "Requested Team Name",
        Arc::new(Mutex::new(Vec::new())),
    );
    team_repository.created_team = team;
    let channel_service = RecordingChannelService::default();
    let create_calls = channel_service.create_calls.clone();
    let ensure_dms_calls = channel_service.ensure_dms_calls.clone();
    let service = TeamServiceImpl::new(
        team_repository,
        channel_service,
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    );

    service
        .create_team(&owner, "Requested Team Name", true)
        .await
        .unwrap();

    let create_calls = create_calls.lock().unwrap();
    assert_eq!(create_calls.len(), 1);
    let call = &create_calls[0];
    assert_eq!(
        call.actor,
        Sender::new_from_user(owner.clone().into_owned())
    );
    assert_eq!(call.actor_org_id, None);
    assert_eq!(call.request.name.as_deref(), Some("Persisted Team Name"));
    assert_eq!(call.request.channel_type, ChannelType::Team);
    assert_eq!(call.request.team_id, Some(team_id));
    assert!(call.request.auto_join_team);
    assert_eq!(
        call.request.participants,
        HashSet::from([owner.into_owned()])
    );
    assert!(ensure_dms_calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn create_team_fails_when_default_team_channel_creation_fails() {
    let owner = MacroUserIdStr::parse_from_str("macro|creator@example.com").unwrap();
    let team = Team::new(
        uuid::Uuid::from_u128(2001),
        "Failed Channel Team".to_string(),
        "FAILED_CHANNEL_TEAM".to_string(),
        owner.clone().into_owned(),
        false,
        false,
    );
    let mut team_repository = MockTeamRepository::new(
        Vec::new(),
        "Failed Channel Team",
        Arc::new(Mutex::new(Vec::new())),
    );
    team_repository.created_team = team;
    let analytics_events = Arc::new(Mutex::new(Vec::new()));
    let event_broker = RecordingEventBroker::default();
    let service = TeamServiceImpl::new_with_analytics(
        team_repository,
        RecordingChannelService {
            fail_create: true,
            ..Default::default()
        },
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
        MockTeamAnalytics::new(analytics_events.clone()),
    )
    .with_event_broker(event_broker.clone());

    let result = service
        .create_team(&owner, "Failed Channel Team", true)
        .await;

    assert!(matches!(result, Err(CreateTeamError::StorageLayerError(_))));
    assert!(analytics_events.lock().unwrap().is_empty());
    assert!(event_broker.events().is_empty());
}

#[tokio::test]
async fn test_create_team_moves_github_installation_to_created_team() {
    let user_id = MacroUserIdStr::parse_from_str("macro|creator@example.com").unwrap();
    let team = Team::new(
        uuid::Uuid::from_u128(2000),
        "New Team".to_string(),
        "NEW_TEAM".to_string(),
        user_id.clone().into_owned(),
        false,
        false,
    );
    let mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>> = Arc::new(Mutex::new(Vec::new()));
    let mut team_repo = MockTeamRepository::new(Vec::new(), "Test Team", mark_sent_calls);
    team_repo.created_team = team.clone();
    let move_calls = team_repo.github_installation_move_calls.clone();

    let service = TeamServiceImpl::new(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    );

    let created_team = service
        .create_team(&user_id, "New Team", true)
        .await
        .unwrap();

    assert_eq!(created_team.id(), team.id());
    assert_eq!(
        *move_calls.lock().unwrap(),
        vec![(user_id.as_ref().to_string(), *team.id())]
    );
}

#[tokio::test]
async fn test_create_team_propagates_github_installation_move_failure() {
    let user_id = MacroUserIdStr::parse_from_str("macro|creator@example.com").unwrap();
    let team = Team::new(
        uuid::Uuid::from_u128(2001),
        "New Team".to_string(),
        "NEW_TEAM".to_string(),
        user_id.clone().into_owned(),
        false,
        false,
    );
    let mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>> = Arc::new(Mutex::new(Vec::new()));
    let mut team_repo = MockTeamRepository::new(Vec::new(), "Test Team", mark_sent_calls);
    team_repo.created_team = team.clone();
    team_repo.fail_github_installation_move = true;
    let move_calls = team_repo.github_installation_move_calls.clone();

    let service = TeamServiceImpl::new(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    );

    let err = service
        .create_team(&user_id, "New Team", true)
        .await
        .err()
        .unwrap();

    assert!(matches!(err, CreateTeamError::StorageLayerError(_)));
    assert_eq!(
        *move_calls.lock().unwrap(),
        vec![(user_id.as_ref().to_string(), *team.id())]
    );
}

#[tokio::test]
async fn team_analytics_create_team_emits_created_event_with_team_id() {
    let user_id = MacroUserIdStr::parse_from_str("macro|creator@example.com").unwrap();
    let team_id = uuid::Uuid::from_u128(2100);
    let team = Team::new(
        team_id,
        "Analytics Team".to_string(),
        "ANALYTICS_TEAM".to_string(),
        user_id.clone().into_owned(),
        false,
        false,
    );
    let mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>> = Arc::new(Mutex::new(Vec::new()));
    let mut team_repo = MockTeamRepository::new(Vec::new(), "Test Team", mark_sent_calls);
    team_repo.created_team = team;

    let events = Arc::new(Mutex::new(Vec::new()));
    let service = build_service_with_analytics(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        MockTeamAnalytics::new(events.clone()),
    );

    service
        .create_team(&user_id, "Analytics Team", true)
        .await
        .unwrap();

    let events = events.lock().unwrap();
    assert_eq!(events.len(), 1);
    match &events[0] {
        TeamAnalyticsEvent::TeamCreated {
            team_id: event_team_id,
            owner_id,
            team_name,
        } => {
            assert_eq!(*event_team_id, team_id);
            assert_eq!(owner_id.as_ref(), user_id.as_ref());
            assert_eq!(team_name, "Analytics Team");
        }
        event => panic!("unexpected event: {event:?}"),
    }
}

#[tokio::test]
async fn team_analytics_failure_is_swallowed_by_create_team() {
    let user_id = MacroUserIdStr::parse_from_str("macro|creator@example.com").unwrap();
    let team_id = uuid::Uuid::from_u128(2101);
    let team = Team::new(
        team_id,
        "Analytics Team".to_string(),
        "ANALYTICS_TEAM".to_string(),
        user_id.clone().into_owned(),
        false,
        false,
    );
    let mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>> = Arc::new(Mutex::new(Vec::new()));
    let mut team_repo = MockTeamRepository::new(Vec::new(), "Test Team", mark_sent_calls);
    team_repo.created_team = team;

    let events = Arc::new(Mutex::new(Vec::new()));
    let service = build_service_with_analytics(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        MockTeamAnalytics::failing(events.clone()),
    );

    let result = service.create_team(&user_id, "Analytics Team", true).await;

    assert!(result.is_ok());
    assert_eq!(events.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn team_analytics_create_team_does_not_emit_when_side_effect_fails() {
    let user_id = MacroUserIdStr::parse_from_str("macro|creator@example.com").unwrap();
    let team = Team::new(
        uuid::Uuid::from_u128(2102),
        "Analytics Team".to_string(),
        "ANALYTICS_TEAM".to_string(),
        user_id.clone().into_owned(),
        false,
        false,
    );
    let mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>> = Arc::new(Mutex::new(Vec::new()));
    let mut team_repo = MockTeamRepository::new(Vec::new(), "Test Team", mark_sent_calls);
    team_repo.created_team = team;
    team_repo.fail_github_installation_move = true;

    let events = Arc::new(Mutex::new(Vec::new()));
    let service = build_service_with_analytics(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        MockTeamAnalytics::new(events.clone()),
    );

    let err = service
        .create_team(&user_id, "Analytics Team", true)
        .await
        .err()
        .unwrap();

    assert!(matches!(err, CreateTeamError::StorageLayerError(_)));
    assert!(events.lock().unwrap().is_empty());
}

#[tokio::test]
async fn invite_users_to_team_enterprise_bypasses_billing_and_preserves_side_effects() {
    let team_id = uuid::Uuid::from_u128(6000);
    let invite_id = uuid::Uuid::from_u128(6001);
    let invited_by = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let mark_sent_calls = Arc::new(Mutex::new(Vec::new()));
    let mut team_repo = MockTeamRepository::new(
        vec![make_invite("member@example.com", invite_id, team_id)],
        "Enterprise Team",
        mark_sent_calls.clone(),
    )
    .with_enterprise(true);
    team_repo.team_plan = Some(TeamPlan::Idea);
    team_repo.seat_count = FORMER_IDEA_MEMBER_LIMIT - 1;

    let enterprise_status_lookup_calls = team_repo.enterprise_status_lookup_calls.clone();
    let get_team_by_id_calls = team_repo.get_team_by_id_calls.clone();
    let invitation_persistence_calls = team_repo.invite_users_to_team_calls.clone();
    let notification_ingress = Arc::new(MockNotificationIngress::new(HashSet::new()));
    let analytics_events = Arc::new(Mutex::new(Vec::new()));
    let service = TeamServiceImpl::new_with_analytics(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        notification_ingress.clone(),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
        MockTeamAnalytics::new(analytics_events.clone()),
    );

    let invite_emails = vec![
        Email::parse_from_str("member@example.com")
            .unwrap()
            .lowercase(),
    ];
    let invites = non_empty::NonEmpty::new(invite_emails.as_slice()).unwrap();
    let receipt = test_team_receipt::<MemberTeamRole>(team_id, &invited_by);

    let result = service
        .invite_users_to_team(receipt, invites, false)
        .await
        .unwrap();

    assert_eq!(result.len(), 1);
    assert_eq!(result[0].team_invite_id, invite_id);
    assert_eq!(*enterprise_status_lookup_calls.lock().unwrap(), 1);
    assert_eq!(*get_team_by_id_calls.lock().unwrap(), 0);

    assert_eq!(*invitation_persistence_calls.lock().unwrap(), 1);
    assert_eq!(notification_ingress.call_count.load(Ordering::SeqCst), 1);
    assert_eq!(*mark_sent_calls.lock().unwrap(), vec![vec![invite_id]]);

    let events = analytics_events.lock().unwrap();
    assert_eq!(events.len(), 1);
    match &events[0] {
        TeamAnalyticsEvent::TeamInvited {
            team_id: event_team_id,
            team_invite_id,
            inviter_id,
            team_name,
        } => {
            assert_eq!(*event_team_id, team_id);
            assert_eq!(*team_invite_id, invite_id);
            assert_eq!(inviter_id.as_ref(), invited_by.as_ref());
            assert_eq!(team_name.as_deref(), Some("Enterprise Team"));
        }
        event => panic!("unexpected event: {event:?}"),
    }
}

/// The inviter name each sent invite email carried, in send order.
fn inviter_names_sent(notification_ingress: &MockNotificationIngress) -> Vec<serde_json::Value> {
    notification_ingress
        .recorded_requests
        .lock()
        .unwrap()
        .iter()
        .map(|request| request["req"]["notification"]["content"]["inviterName"].clone())
        .collect()
}

/// Invites one member and returns the inviter names the invite emails carried.
async fn inviter_names_for_invite(team_repo: MockTeamRepository) -> Vec<serde_json::Value> {
    let team_id = uuid::Uuid::from_u128(7200);
    let owner_id = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let notification_ingress = Arc::new(MockNotificationIngress::new(HashSet::new()));
    let service = TeamServiceImpl::new(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        notification_ingress.clone(),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    );

    let invites = vec![
        Email::parse_from_str("member@example.com")
            .unwrap()
            .lowercase(),
    ];
    let invites = non_empty::NonEmpty::new(invites.as_slice()).unwrap();
    service
        .invite_users_to_team(
            test_team_receipt::<MemberTeamRole>(team_id, &owner_id),
            invites,
            false,
        )
        .await
        .unwrap();

    inviter_names_sent(&notification_ingress)
}

fn invite_name_team_repo() -> MockTeamRepository {
    let team_id = uuid::Uuid::from_u128(7200);
    MockTeamRepository::new(
        vec![make_invite(
            "member@example.com",
            uuid::Uuid::from_u128(7201),
            team_id,
        )],
        "Acme",
        Arc::new(Mutex::new(Vec::new())),
    )
}

#[tokio::test]
async fn invite_email_names_the_inviter() {
    let names = inviter_names_for_invite(invite_name_team_repo()).await;
    assert_eq!(names, ["Olivia Owner"]);
}

/// The email falls back to the inviter's address, so neither a missing name
/// nor a failed lookup stops the invite.
#[tokio::test]
async fn invite_email_is_sent_without_the_inviters_name() {
    let mut unnamed = invite_name_team_repo();
    unnamed.user_display_name = None;
    let mut failed = invite_name_team_repo();
    failed.fail_user_display_name = true;

    for team_repo in [unnamed, failed] {
        let names = inviter_names_for_invite(team_repo).await;
        assert_eq!(names, [serde_json::Value::Null]);
    }
}

#[tokio::test]
async fn invite_users_to_team_blocked_for_member_when_non_admin_invites_disabled() {
    let team_id = uuid::Uuid::from_u128(6100);
    let invite_id = uuid::Uuid::from_u128(6101);
    let invited_by = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let mark_sent_calls = Arc::new(Mutex::new(Vec::new()));
    let team_repo = MockTeamRepository::new(
        vec![make_invite("new@example.com", invite_id, team_id)],
        "Locked Down Team",
        mark_sent_calls.clone(),
    )
    .with_enterprise(true)
    .with_allow_non_admin_invites(false)
    .with_caller_team_role(Some(TeamRole::Member));

    let invitation_persistence_calls = team_repo.invite_users_to_team_calls.clone();

    let service = TeamServiceImpl::new(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    );

    let invite_emails = vec![
        Email::parse_from_str("new@example.com")
            .unwrap()
            .lowercase(),
    ];
    let invites = non_empty::NonEmpty::new(invite_emails.as_slice()).unwrap();
    let receipt = test_team_receipt::<MemberTeamRole>(team_id, &invited_by);

    let error = service
        .invite_users_to_team(receipt, invites, false)
        .await
        .unwrap_err();

    assert!(matches!(
        error,
        InviteUsersToTeamError::NonAdminInvitesDisabled
    ));
    assert_eq!(*invitation_persistence_calls.lock().unwrap(), 0);
    assert!(mark_sent_calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn invite_users_to_team_caps_new_invites_per_day() {
    let team_id = uuid::Uuid::from_u128(6140);
    let invite_id = uuid::Uuid::from_u128(6141);
    let invited_by = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let mark_sent_calls = Arc::new(Mutex::new(Vec::new()));
    let mut team_repo = MockTeamRepository::new(
        vec![make_invite("new@example.com", invite_id, team_id)],
        "Busy Team",
        mark_sent_calls.clone(),
    );
    let recent = |n: u128, created_at| TeamInviteDetails {
        id: uuid::Uuid::from_u128(7000 + n),
        email: format!("invitee{n}@example.com"),
        team_id,
        team_role: TeamRole::Member,
        invited_by: "macro|owner@example.com".to_string(),
        created_at,
        last_sent_at: created_at,
        is_agent: false,
    };
    let now = chrono::Utc::now();
    // A day-old invite no longer counts toward today's limit.
    team_repo.pending_team_invites = (0..MAX_TEAM_INVITES_PER_DAY as u128)
        .map(|n| recent(n, now))
        .chain([recent(999, now - chrono::Duration::days(2))])
        .collect();
    let invitation_persistence_calls = team_repo.invite_users_to_team_calls.clone();

    let service = TeamServiceImpl::new(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    );

    let invite_emails = vec![
        Email::parse_from_str("new@example.com")
            .unwrap()
            .lowercase(),
    ];
    let error = service
        .invite_users_to_team(
            test_team_receipt::<MemberTeamRole>(team_id, &invited_by),
            non_empty::NonEmpty::new(invite_emails.as_slice()).unwrap(),
            false,
        )
        .await
        .unwrap_err();

    assert!(matches!(error, InviteUsersToTeamError::TooManyEmails));
    assert_eq!(*invitation_persistence_calls.lock().unwrap(), 0);
    assert!(mark_sent_calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn invite_users_to_team_allowed_for_admin_when_non_admin_invites_disabled() {
    let team_id = uuid::Uuid::from_u128(6110);
    let invite_id = uuid::Uuid::from_u128(6111);
    let invited_by = MacroUserIdStr::parse_from_str("macro|admin@example.com").unwrap();
    let mark_sent_calls = Arc::new(Mutex::new(Vec::new()));
    let team_repo = MockTeamRepository::new(
        vec![make_invite("new@example.com", invite_id, team_id)],
        "Locked Down Team",
        mark_sent_calls.clone(),
    )
    .with_enterprise(true)
    .with_allow_non_admin_invites(false)
    .with_caller_team_role(Some(TeamRole::Admin));

    let invitation_persistence_calls = team_repo.invite_users_to_team_calls.clone();

    let service = TeamServiceImpl::new(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    );

    let invite_emails = vec![
        Email::parse_from_str("new@example.com")
            .unwrap()
            .lowercase(),
    ];
    let invites = non_empty::NonEmpty::new(invite_emails.as_slice()).unwrap();
    let receipt = test_team_receipt::<MemberTeamRole>(team_id, &invited_by);

    let result = service
        .invite_users_to_team(receipt, invites, false)
        .await
        .unwrap();

    assert_eq!(result.len(), 1);
    assert_eq!(result[0].team_invite_id, invite_id);
    assert_eq!(*invitation_persistence_calls.lock().unwrap(), 1);
}

#[tokio::test]
async fn toggle_allow_non_admin_invites_delegates_to_repository() {
    let team_id = uuid::Uuid::from_u128(6120);
    let owner = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let mark_sent_calls = Arc::new(Mutex::new(Vec::new()));
    let team_repo = MockTeamRepository::new(vec![], "Team", mark_sent_calls);
    let toggle_calls = team_repo.non_admin_invites_toggle_calls.clone();

    let service = TeamServiceImpl::new(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    );

    let receipt = test_team_receipt::<AdminTeamRole>(team_id, &owner);

    // Mock defaults to allow=true, so a toggle returns false.
    let allow = service
        .toggle_allow_non_admin_invites(receipt)
        .await
        .unwrap();

    assert!(!allow);
    assert_eq!(*toggle_calls.lock().unwrap(), vec![team_id]);
}

#[tokio::test]
async fn invite_users_to_team_enterprise_allows_invites_past_former_plan_limit() {
    let team_id = uuid::Uuid::from_u128(6010);
    let invite_id = uuid::Uuid::from_u128(6011);
    let invited_by = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let mark_sent_calls = Arc::new(Mutex::new(Vec::new()));
    let mut team_repo = MockTeamRepository::new(
        vec![make_invite("member@example.com", invite_id, team_id)],
        "Enterprise Team",
        mark_sent_calls.clone(),
    )
    .with_enterprise(true);
    team_repo.team_plan = Some(TeamPlan::Idea);
    team_repo.seat_count = FORMER_IDEA_MEMBER_LIMIT;
    let invitation_persistence_calls = team_repo.invite_users_to_team_calls.clone();
    let notification_ingress = Arc::new(MockNotificationIngress::new(HashSet::new()));
    let analytics_events = Arc::new(Mutex::new(Vec::new()));
    let service = TeamServiceImpl::new_with_analytics(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        notification_ingress.clone(),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
        MockTeamAnalytics::new(analytics_events.clone()),
    );

    let invite_emails = vec![
        Email::parse_from_str("member@example.com")
            .unwrap()
            .lowercase(),
    ];
    let invites = non_empty::NonEmpty::new(invite_emails.as_slice()).unwrap();
    let receipt = test_team_receipt::<MemberTeamRole>(team_id, &invited_by);

    let result = service
        .invite_users_to_team(receipt, invites, false)
        .await
        .unwrap();

    assert_eq!(result.len(), 1);
    assert_eq!(result[0].team_invite_id, invite_id);
    assert_eq!(*invitation_persistence_calls.lock().unwrap(), 1);
    assert_eq!(notification_ingress.call_count.load(Ordering::SeqCst), 1);
    assert_eq!(*mark_sent_calls.lock().unwrap(), vec![vec![invite_id]]);
    assert_eq!(analytics_events.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn invite_users_to_team_enterprise_status_lookup_failure_precedes_persistence() {
    let team_id = uuid::Uuid::from_u128(6020);
    let invite_id = uuid::Uuid::from_u128(6021);
    let invited_by = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let mark_sent_calls = Arc::new(Mutex::new(Vec::new()));
    let mut team_repo = MockTeamRepository::new(
        vec![make_invite("member@example.com", invite_id, team_id)],
        "Enterprise Team",
        mark_sent_calls,
    );
    team_repo.fail_enterprise_status_lookup = true;

    let enterprise_status_lookup_calls = team_repo.enterprise_status_lookup_calls.clone();
    let invitation_persistence_calls = team_repo.invite_users_to_team_calls.clone();
    let service = TeamServiceImpl::new(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    );

    let invite_emails = vec![
        Email::parse_from_str("member@example.com")
            .unwrap()
            .lowercase(),
    ];
    let invites = non_empty::NonEmpty::new(invite_emails.as_slice()).unwrap();
    let receipt = test_team_receipt::<MemberTeamRole>(team_id, &invited_by);

    let error = service
        .invite_users_to_team(receipt, invites, false)
        .await
        .unwrap_err();

    assert!(matches!(
        error,
        InviteUsersToTeamError::TeamError(TeamError::StorageLayerError(_))
    ));
    assert_eq!(*enterprise_status_lookup_calls.lock().unwrap(), 1);
    assert_eq!(*invitation_persistence_calls.lock().unwrap(), 0);
}

/// When one notification fails, only the successful invite IDs are passed to
/// mark_invites_sent.
#[tokio::test]
async fn test_invite_marks_sent_only_for_successful_notifications() {
    let team_id = uuid::Uuid::from_u128(1);
    let invite_id_1 = uuid::Uuid::from_u128(101);
    let invite_id_2 = uuid::Uuid::from_u128(102);
    let invite_id_3 = uuid::Uuid::from_u128(103);

    let invites = vec![
        make_invite("alice@example.com", invite_id_1, team_id),
        make_invite("bob@example.com", invite_id_2, team_id),
        make_invite("carol@example.com", invite_id_3, team_id),
    ];

    // The second notification (bob, index 1) will fail
    let fail_indices = HashSet::from([1]);
    let mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>> = Arc::new(Mutex::new(Vec::new()));

    let (service, _notification_ingress) =
        build_service(invites, fail_indices, mark_sent_calls.clone());

    let invited_by = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let invites = vec![
        Email::parse_from_str("alice@example.com")
            .unwrap()
            .lowercase(),
        Email::parse_from_str("bob@example.com")
            .unwrap()
            .lowercase(),
        Email::parse_from_str("carol@example.com")
            .unwrap()
            .lowercase(),
    ];
    let invites = non_empty::NonEmpty::new(invites.as_slice()).unwrap();

    let receipt = test_team_receipt::<MemberTeamRole>(team_id, &invited_by);
    let result = service
        .invite_users_to_team(receipt, invites, false)
        .await
        .unwrap();

    // All three invites should be returned regardless of notification success
    assert_eq!(result.len(), 3);

    // mark_invites_sent should be called once with only alice and carol's IDs
    let marks = mark_sent_calls.lock().unwrap();
    assert_eq!(marks.len(), 1);
    let marked_ids = &marks[0];
    assert_eq!(marked_ids.len(), 2);
    assert!(marked_ids.contains(&invite_id_1)); // alice succeeded
    assert!(!marked_ids.contains(&invite_id_2)); // bob failed
    assert!(marked_ids.contains(&invite_id_3)); // carol succeeded
}

/// When all notifications fail, mark_invites_sent is never called.
#[tokio::test]
async fn test_invite_does_not_call_mark_sent_when_all_notifications_fail() {
    let team_id = uuid::Uuid::from_u128(1);
    let invite_id = uuid::Uuid::from_u128(201);

    let invites = vec![make_invite("fail@example.com", invite_id, team_id)];

    // The only notification (index 0) fails
    let fail_indices = HashSet::from([0]);
    let mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>> = Arc::new(Mutex::new(Vec::new()));

    let (service, _notification_ingress) =
        build_service(invites, fail_indices, mark_sent_calls.clone());

    let invited_by = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let invites = vec![
        Email::parse_from_str("fail@example.com")
            .unwrap()
            .lowercase(),
    ];
    let invites = non_empty::NonEmpty::new(invites.as_slice()).unwrap();

    let receipt = test_team_receipt::<MemberTeamRole>(team_id, &invited_by);
    service
        .invite_users_to_team(receipt, invites, false)
        .await
        .unwrap();

    // mark_invites_sent should NOT be called since all notifications failed
    assert!(mark_sent_calls.lock().unwrap().is_empty());
}

/// When all notifications succeed, all invite IDs are passed to mark_invites_sent.
#[tokio::test]
async fn test_invite_marks_all_sent_when_all_notifications_succeed() {
    let team_id = uuid::Uuid::from_u128(1);
    let invite_id_1 = uuid::Uuid::from_u128(301);
    let invite_id_2 = uuid::Uuid::from_u128(302);

    let invites = vec![
        make_invite("one@example.com", invite_id_1, team_id),
        make_invite("two@example.com", invite_id_2, team_id),
    ];

    let mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>> = Arc::new(Mutex::new(Vec::new()));

    let (service, _notification_ingress) = build_service(
        invites,
        HashSet::new(), // all succeed
        mark_sent_calls.clone(),
    );

    let invited_by = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let invites = vec![
        Email::parse_from_str("one@example.com")
            .unwrap()
            .lowercase(),
        Email::parse_from_str("two@example.com")
            .unwrap()
            .lowercase(),
    ];
    let invites = non_empty::NonEmpty::new(invites.as_slice()).unwrap();

    let receipt = test_team_receipt::<MemberTeamRole>(team_id, &invited_by);
    service
        .invite_users_to_team(receipt, invites, false)
        .await
        .unwrap();

    let marks = mark_sent_calls.lock().unwrap();
    assert_eq!(marks.len(), 1);
    let marked_ids = &marks[0];
    assert_eq!(marked_ids.len(), 2);
    assert!(marked_ids.contains(&invite_id_1));
    assert!(marked_ids.contains(&invite_id_2));
}

#[tokio::test]
async fn team_analytics_invite_users_emits_invited_events_with_team_id() {
    let team_id = uuid::Uuid::from_u128(310);
    let invite_id_1 = uuid::Uuid::from_u128(311);
    let invite_id_2 = uuid::Uuid::from_u128(312);
    let invites_to_return = vec![
        make_invite("one@example.com", invite_id_1, team_id),
        make_invite("two@example.com", invite_id_2, team_id),
    ];
    let mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>> = Arc::new(Mutex::new(Vec::new()));
    let team_repo = MockTeamRepository::new(invites_to_return, "Test Team", mark_sent_calls);
    let events = Arc::new(Mutex::new(Vec::new()));
    let service = build_service_with_analytics(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        MockTeamAnalytics::new(events.clone()),
    );

    let invited_by = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let invites = vec![
        Email::parse_from_str("one@example.com")
            .unwrap()
            .lowercase(),
        Email::parse_from_str("two@example.com")
            .unwrap()
            .lowercase(),
    ];
    let invites = non_empty::NonEmpty::new(invites.as_slice()).unwrap();
    let receipt = test_team_receipt::<MemberTeamRole>(team_id, &invited_by);

    service
        .invite_users_to_team(receipt, invites, false)
        .await
        .unwrap();

    let events = events.lock().unwrap();
    assert_eq!(events.len(), 2);
    for (event, expected_invite_id) in events.iter().zip([invite_id_1, invite_id_2]) {
        match event {
            TeamAnalyticsEvent::TeamInvited {
                team_id: event_team_id,
                team_invite_id,
                inviter_id,
                team_name,
            } => {
                assert_eq!(*event_team_id, team_id);
                assert_eq!(*team_invite_id, expected_invite_id);
                assert_eq!(inviter_id.as_ref(), invited_by.as_ref());
                assert_eq!(team_name.as_deref(), Some("Test Team"));
            }
            event => panic!("unexpected event: {event:?}"),
        }
    }
}

#[tokio::test]
async fn team_analytics_invite_users_does_not_emit_when_invite_creation_fails() {
    let team_id = uuid::Uuid::from_u128(313);
    let invite_id = uuid::Uuid::from_u128(314);
    let mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>> = Arc::new(Mutex::new(Vec::new()));
    let mut team_repo = MockTeamRepository::new(
        vec![make_invite("one@example.com", invite_id, team_id)],
        "Test Team",
        mark_sent_calls,
    );
    team_repo.fail_invite_users_to_team = true;
    let events = Arc::new(Mutex::new(Vec::new()));
    let service = build_service_with_analytics(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        MockTeamAnalytics::new(events.clone()),
    );

    let invited_by = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let invites = vec![
        Email::parse_from_str("one@example.com")
            .unwrap()
            .lowercase(),
    ];
    let invites = non_empty::NonEmpty::new(invites.as_slice()).unwrap();
    let receipt = test_team_receipt::<MemberTeamRole>(team_id, &invited_by);

    let err = service
        .invite_users_to_team(receipt, invites, false)
        .await
        .err()
        .unwrap();

    assert!(matches!(err, InviteUsersToTeamError::StorageLayerError(_)));
    assert!(events.lock().unwrap().is_empty());
}

/// get_team reports the `crm_enabled` flag stored on the team row.
#[tokio::test]
async fn test_get_team_reports_crm_enabled() {
    let team_id = uuid::Uuid::from_u128(1);
    let owner_id = MacroUserIdStr::parse_from_str("macro|owner@example.com")
        .unwrap()
        .into_owned();
    let team = Team::new(
        team_id,
        "Test Team".to_string(),
        "TEST_TEAM".to_string(),
        owner_id.clone(),
        true,
        false,
    );

    let mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>> = Arc::new(Mutex::new(Vec::new()));
    let team_repo =
        MockTeamRepository::new(Vec::new(), "Test Team", mark_sent_calls).with_team(team);
    let notification_ingress = Arc::new(MockNotificationIngress::new(HashSet::new()));
    let service = TeamServiceImpl::new(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        notification_ingress,
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    );

    let receipt = test_team_receipt::<MemberTeamRole>(team_id, &owner_id);
    let team = service.get_team(receipt).await.unwrap();
    assert!(team.team.crm_enabled());
}

/// CrmEnqueuer that records which users had a populate or depopulate enqueued.
#[derive(Clone, Default)]
struct RecordingCrmEnqueuer {
    populated: Arc<Mutex<Vec<String>>>,
    depopulated: Arc<Mutex<Vec<(uuid::Uuid, String)>>>,
    fail: bool,
}

impl RecordingCrmEnqueuer {
    fn failing() -> Self {
        Self {
            fail: true,
            ..Self::default()
        }
    }
}

impl CrmEnqueuer for RecordingCrmEnqueuer {
    type Err = &'static str;

    async fn enqueue_populate_crm_for_user(
        &self,
        macro_id: &MacroUserIdStr<'_>,
    ) -> Result<(), Self::Err> {
        self.populated
            .lock()
            .unwrap()
            .push(macro_id.as_ref().to_string());
        if self.fail {
            Err("CRM enqueue failed")
        } else {
            Ok(())
        }
    }

    async fn enqueue_depopulate_crm_for_user(
        &self,
        team_id: &uuid::Uuid,
        macro_id: &MacroUserIdStr<'_>,
    ) -> Result<(), Self::Err> {
        self.depopulated
            .lock()
            .unwrap()
            .push((*team_id, macro_id.as_ref().to_string()));
        if self.fail {
            Err("CRM enqueue failed")
        } else {
            Ok(())
        }
    }
}

fn build_crm_enable_service(
    team_id: uuid::Uuid,
    member_ids: &[&str],
) -> (impl TeamService, Arc<Mutex<Vec<String>>>) {
    let members = member_ids
        .iter()
        .map(|id| TeamMember {
            team_id,
            user_id: MacroUserIdStr::parse_from_str(id).unwrap().into_owned(),
            role: TeamRole::Member,
            plan: SeatPlan::Premium,
        })
        .collect();
    let mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>> = Arc::new(Mutex::new(Vec::new()));
    let team_repo = MockTeamRepository::new(Vec::new(), "Test Team", mark_sent_calls)
        .with_team_members(members);
    let enqueuer = RecordingCrmEnqueuer::default();
    let populated = enqueuer.populated.clone();
    let notification_ingress = Arc::new(MockNotificationIngress::new(HashSet::new()));
    let service = TeamServiceImpl::new(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        notification_ingress,
        enqueuer,
        // NoOp reports every enable_crm call as a fresh false → true flip.
        NoOpTeamCrmSettingsRepository,
    );
    (service, populated)
}

/// A legacy team toggle can no longer authorize other members' mailboxes.
#[tokio::test]
async fn legacy_enable_never_enqueues_mailbox_backfill() {
    let team_id = uuid::Uuid::from_u128(7);
    let owner_id = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let (service, populated) = build_crm_enable_service(
        team_id,
        &["macro|owner@example.com", "macro|member@example.com"],
    );
    for backfill in [true, false] {
        let receipt = test_team_receipt::<AdminTeamRole>(team_id, &owner_id);
        let response = service
            .set_team_crm_enabled(receipt, true, backfill)
            .await
            .unwrap();
        assert!(response.enabled);
        assert!(!response.changed);
        assert_eq!(response.backfill_enqueued, 0);
        assert_eq!(response.backfill_failed, 0);
    }
    assert!(populated.lock().unwrap().is_empty());
}

/// Old clients cannot invoke the destructive team-wide disable/purge flow.
#[tokio::test]
async fn legacy_disable_is_rejected_without_purging_crm() {
    let team_id = uuid::Uuid::from_u128(7);
    let owner_id = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let (service, populated) = build_crm_enable_service(team_id, &["macro|owner@example.com"]);
    let receipt = test_team_receipt::<AdminTeamRole>(team_id, &owner_id);
    assert!(matches!(
        service.set_team_crm_enabled(receipt, false, false).await,
        Err(TeamError::BadRequest(_))
    ));
    assert!(populated.lock().unwrap().is_empty());
}

fn build_service_with_repo_and_broker(
    team_repo: MockTeamRepository,
    event_broker: RecordingEventBroker,
) -> impl TeamService {
    TeamServiceImpl::new(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    )
    .with_event_broker(event_broker)
    .with_owned_entity_cleanup(RecordingOwnedEntityCleanup::default())
}

fn build_service_with_team(
    team: Team,
) -> (
    impl TeamService,
    Arc<Mutex<Vec<(uuid::Uuid, String, TeamRole)>>>,
    Arc<Mutex<Vec<(uuid::Uuid, Option<String>, Option<String>)>>>,
) {
    let mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>> = Arc::new(Mutex::new(Vec::new()));
    let team_repo =
        MockTeamRepository::new(Vec::new(), "Test Team", mark_sent_calls).with_team(team);
    let role_calls = team_repo.patch_team_user_role_calls.clone();
    let name_calls = team_repo.patch_team_name_calls.clone();
    let notification_ingress = Arc::new(MockNotificationIngress::new(HashSet::new()));
    let service = TeamServiceImpl::new(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        notification_ingress,
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    );
    (service, role_calls, name_calls)
}

/// Attempting to assign the Owner role via patch_team is rejected.
#[tokio::test]
async fn test_patch_team_rejects_owner_role_assignment() {
    let team_id = uuid::Uuid::from_u128(1);
    let owner_id = MacroUserIdStr::parse_from_str("macro|owner@example.com")
        .unwrap()
        .into_owned();
    let team = Team::new(
        team_id,
        "Test Team".to_string(),
        "TEST_TEAM".to_string(),
        owner_id,
        false,
        false,
    );

    let (service, role_calls, name_calls) = build_service_with_team(team);

    let req = PatchTeamRequest {
        member_crm_access: None,
        name: Some("New Name".to_string()),
        slug: Some("new-team".to_string()),
        user_role_updates: Some(vec![PatchTeamUserRole {
            team_user_id: MacroUserIdStr::parse_from_str("macro|member@example.com")
                .unwrap()
                .into_owned(),
            role: TeamRole::Owner,
        }]),
        default_link_share: None,
        language: None,
    };

    let receipt = test_team_receipt::<AdminTeamRole>(
        team_id,
        &MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap(),
    );
    let err = service.patch_team(receipt, &req).await.err().unwrap();
    assert!(matches!(err, TeamError::BadRequest(_)));
    assert!(role_calls.lock().unwrap().is_empty());
    assert!(name_calls.lock().unwrap().is_empty());
}

/// Attempting to modify the team owner's role via patch_team is rejected.
#[tokio::test]
async fn test_patch_team_rejects_owner_downgrade() {
    let team_id = uuid::Uuid::from_u128(1);
    let owner_id = MacroUserIdStr::parse_from_str("macro|owner@example.com")
        .unwrap()
        .into_owned();
    let team = Team::new(
        team_id,
        "Test Team".to_string(),
        "TEST_TEAM".to_string(),
        owner_id.clone(),
        false,
        false,
    );

    let (service, role_calls, name_calls) = build_service_with_team(team);

    let req = PatchTeamRequest {
        member_crm_access: None,
        name: None,
        slug: None,
        user_role_updates: Some(vec![PatchTeamUserRole {
            team_user_id: owner_id.clone(),
            role: TeamRole::Member,
        }]),
        default_link_share: None,
        language: None,
    };

    let receipt = test_team_receipt::<AdminTeamRole>(team_id, &owner_id);
    let err = service.patch_team(receipt, &req).await.err().unwrap();
    assert!(matches!(err, TeamError::BadRequest(_)));
    assert!(role_calls.lock().unwrap().is_empty());
    assert!(name_calls.lock().unwrap().is_empty());
}

/// Valid role updates are applied and the team name is also updated.
#[tokio::test]
async fn test_patch_team_applies_role_updates_and_name() {
    let team_id = uuid::Uuid::from_u128(1);
    let owner_id = MacroUserIdStr::parse_from_str("macro|owner@example.com")
        .unwrap()
        .into_owned();
    let member_id = MacroUserIdStr::parse_from_str("macro|member@example.com")
        .unwrap()
        .into_owned();
    let admin_id = MacroUserIdStr::parse_from_str("macro|admin@example.com")
        .unwrap()
        .into_owned();
    let team = Team::new(
        team_id,
        "Old Name".to_string(),
        "OLD_NAME".to_string(),
        owner_id.clone(),
        false,
        false,
    );

    let (service, role_calls, name_calls) = build_service_with_team(team);

    let req = PatchTeamRequest {
        member_crm_access: None,
        name: Some("New Name".to_string()),
        slug: Some("new-team slug".to_string()),
        user_role_updates: Some(vec![
            PatchTeamUserRole {
                team_user_id: member_id.clone(),
                role: TeamRole::Admin,
            },
            PatchTeamUserRole {
                team_user_id: admin_id.clone(),
                role: TeamRole::Member,
            },
        ]),
        default_link_share: None,
        language: None,
    };

    let receipt = test_team_receipt::<AdminTeamRole>(team_id, &owner_id);
    service.patch_team(receipt, &req).await.unwrap();

    let role_calls = role_calls.lock().unwrap();
    assert_eq!(role_calls.len(), 2);
    assert_eq!(
        role_calls[0],
        (team_id, member_id.as_ref().to_string(), TeamRole::Admin)
    );
    assert_eq!(
        role_calls[1],
        (team_id, admin_id.as_ref().to_string(), TeamRole::Member)
    );

    let name_calls = name_calls.lock().unwrap();
    assert_eq!(name_calls.len(), 1);
    assert_eq!(
        name_calls[0],
        (
            team_id,
            Some("New Name".to_string()),
            Some("new-team slug".to_string())
        )
    );
}

/// Empty user_role_updates vec is a no-op for roles but still applies name.
#[tokio::test]
async fn test_patch_team_empty_role_updates() {
    let team_id = uuid::Uuid::from_u128(1);
    let owner_id = MacroUserIdStr::parse_from_str("macro|owner@example.com")
        .unwrap()
        .into_owned();
    let team = Team::new(
        team_id,
        "Old Name".to_string(),
        "OLD_NAME".to_string(),
        owner_id.clone(),
        false,
        false,
    );

    let (service, role_calls, name_calls) = build_service_with_team(team);

    let req = PatchTeamRequest {
        member_crm_access: None,
        name: Some("New Name".to_string()),
        slug: None,
        user_role_updates: Some(Vec::new()),
        default_link_share: None,
        language: None,
    };

    let receipt = test_team_receipt::<AdminTeamRole>(team_id, &owner_id);
    service.patch_team(receipt, &req).await.unwrap();

    assert!(role_calls.lock().unwrap().is_empty());
    let name_calls = name_calls.lock().unwrap();
    assert_eq!(name_calls.len(), 1);
    assert_eq!(name_calls[0], (team_id, Some("New Name".to_string()), None));
}

#[tokio::test]
async fn test_patch_team_metadata_publishes_updated_with_omitted_fields() {
    let team_id = uuid::Uuid::from_u128(801);
    let actor = MacroUserIdStr::parse_from_str("macro|admin@example.com").unwrap();
    let broker = RecordingEventBroker::default();
    let service = build_service_with_repo_and_broker(
        MockTeamRepository::new(Vec::new(), "Team", Arc::new(Mutex::new(Vec::new()))),
        broker.clone(),
    );
    let request = PatchTeamRequest {
        member_crm_access: None,
        name: Some("Renamed".to_string()),
        slug: None,
        user_role_updates: None,
        default_link_share: None,
        language: None,
    };

    service
        .patch_team(
            test_team_receipt::<AdminTeamRole>(team_id, &actor),
            &request,
        )
        .await
        .unwrap();

    let events = broker.events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].envelope["event_type"], "team.updated");
    let metadata = &events[0].envelope["metadata"];
    assert_eq!(metadata["actor_user_id"], actor.as_ref());
    assert_eq!(metadata["name"], "Renamed");
    assert!(metadata["slug"].is_null());
}

#[tokio::test]
async fn test_patch_team_role_only_publishes_previous_role_without_updated_event() {
    let team_id = uuid::Uuid::from_u128(802);
    let owner = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let member = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let mut repo = MockTeamRepository::new(Vec::new(), "Team", Arc::new(Mutex::new(Vec::new())))
        .with_team(Team::new(
            team_id,
            "Team".to_string(),
            "team".to_string(),
            owner.clone().into_owned(),
            false,
            false,
        ));
    repo.team_members = vec![make_team_member(team_id, member.as_ref(), TeamRole::Member)];
    let broker = RecordingEventBroker::default();
    let service = build_service_with_repo_and_broker(repo, broker.clone());
    let request = PatchTeamRequest {
        member_crm_access: None,
        name: None,
        slug: None,
        user_role_updates: Some(vec![PatchTeamUserRole {
            team_user_id: member.clone().into_owned(),
            role: TeamRole::Admin,
        }]),
        default_link_share: None,
        language: None,
    };

    service
        .patch_team(
            test_team_receipt::<AdminTeamRole>(team_id, &owner),
            &request,
        )
        .await
        .unwrap();

    let events = broker.events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].envelope["event_type"], "team.member_role_changed");
    let metadata = &events[0].envelope["metadata"];
    assert_eq!(metadata["previous_role"], "member");
    assert_eq!(metadata["role"], "admin");
    assert_eq!(metadata["actor_user_id"], owner.as_ref());
}

#[tokio::test]
async fn test_patch_team_partial_role_failure_keeps_ordered_success_events() {
    let team_id = uuid::Uuid::from_u128(803);
    let owner = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let first = MacroUserIdStr::parse_from_str("macro|first@example.com").unwrap();
    let second = MacroUserIdStr::parse_from_str("macro|second@example.com").unwrap();
    let mut repo = MockTeamRepository::new(Vec::new(), "Team", Arc::new(Mutex::new(Vec::new())))
        .with_team(Team::new(
            team_id,
            "Team".to_string(),
            "team".to_string(),
            owner.clone().into_owned(),
            false,
            false,
        ));
    repo.team_members = vec![
        make_team_member(team_id, first.as_ref(), TeamRole::Member),
        make_team_member(team_id, second.as_ref(), TeamRole::Admin),
    ];
    repo.fail_patch_team_user_role_at = Some(2);
    let broker = RecordingEventBroker::default();
    let service = build_service_with_repo_and_broker(repo, broker.clone());
    let request = PatchTeamRequest {
        member_crm_access: None,
        name: None,
        slug: None,
        user_role_updates: Some(vec![
            PatchTeamUserRole {
                team_user_id: first.clone().into_owned(),
                role: TeamRole::Admin,
            },
            PatchTeamUserRole {
                team_user_id: second.clone().into_owned(),
                role: TeamRole::Member,
            },
        ]),
        default_link_share: None,
        language: None,
    };

    assert!(
        service
            .patch_team(
                test_team_receipt::<AdminTeamRole>(team_id, &owner),
                &request
            )
            .await
            .is_err()
    );

    let events = broker.events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].envelope["metadata"]["member_id"], first.as_ref());
}

#[tokio::test]
async fn test_patch_team_repository_failure_does_not_publish_updated() {
    let team_id = uuid::Uuid::from_u128(804);
    let actor = MacroUserIdStr::parse_from_str("macro|admin@example.com").unwrap();
    let mut repo = MockTeamRepository::new(Vec::new(), "Team", Arc::new(Mutex::new(Vec::new())));
    repo.fail_patch_team = true;
    let broker = RecordingEventBroker::default();
    let service = build_service_with_repo_and_broker(repo, broker.clone());
    let request = PatchTeamRequest {
        member_crm_access: None,
        name: Some("Renamed".to_string()),
        slug: None,
        user_role_updates: None,
        default_link_share: None,
        language: None,
    };

    assert!(
        service
            .patch_team(
                test_team_receipt::<AdminTeamRole>(team_id, &actor),
                &request
            )
            .await
            .is_err()
    );
    assert!(broker.events().is_empty());
}

#[tokio::test]
async fn test_toggle_auto_join_domain_publishes_enabled_and_disabled_states() {
    let team_id = uuid::Uuid::from_u128(805);
    let actor = MacroUserIdStr::parse_from_str("macro|admin@example.com").unwrap();

    for expected_domain in [Some("example.com".to_string()), None] {
        let mut repo =
            MockTeamRepository::new(Vec::new(), "Team", Arc::new(Mutex::new(Vec::new())));
        repo.auto_join_toggle_result = expected_domain.clone();
        let broker = RecordingEventBroker::default();
        let service = build_service_with_repo_and_broker(repo, broker.clone());

        let result = service
            .toggle_auto_join_domain(test_team_receipt::<AdminTeamRole>(team_id, &actor))
            .await
            .unwrap();

        assert_eq!(result, expected_domain);
        let events = broker.events();
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].envelope["event_type"],
            "team.auto_join_domain_toggled"
        );
        assert_eq!(
            events[0].envelope["metadata"]["auto_join_domain"],
            serde_json::to_value(expected_domain).unwrap()
        );
        assert_eq!(
            events[0].envelope["metadata"]["actor_user_id"],
            actor.as_ref()
        );
    }
}

#[tokio::test]
async fn test_toggle_auto_join_domain_failure_does_not_publish_event() {
    let team_id = uuid::Uuid::from_u128(806);
    let actor = MacroUserIdStr::parse_from_str("macro|admin@example.com").unwrap();
    let mut repo = MockTeamRepository::new(Vec::new(), "Team", Arc::new(Mutex::new(Vec::new())));
    repo.fail_auto_join_toggle = true;
    let broker = RecordingEventBroker::default();
    let service = build_service_with_repo_and_broker(repo, broker.clone());

    assert!(
        service
            .toggle_auto_join_domain(test_team_receipt::<AdminTeamRole>(team_id, &actor))
            .await
            .is_err()
    );
    assert!(broker.events().is_empty());
}

#[tokio::test]
async fn test_delete_team_publishes_single_event_with_member_snapshot() {
    let team_id = uuid::Uuid::from_u128(807);
    let owner = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let member = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let mut repo = MockTeamRepository::new(Vec::new(), "Team", Arc::new(Mutex::new(Vec::new())));
    repo.team_members = vec![
        make_team_member(team_id, owner.as_ref(), TeamRole::Owner),
        make_team_member(team_id, member.as_ref(), TeamRole::Member),
    ];
    let broker = RecordingEventBroker::default();
    let service = build_service_with_repo_and_broker(repo, broker.clone());

    service
        .delete_team(test_team_receipt::<OwnerTeamRole>(team_id, &owner))
        .await
        .unwrap();

    let events = broker.events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].envelope["event_type"], "team.deleted");
    let metadata = &events[0].envelope["metadata"];
    assert_eq!(metadata["actor_user_id"], owner.as_ref());
    assert_eq!(
        metadata["member_user_ids"],
        serde_json::json!([owner.as_ref(), member.as_ref()])
    );
}

#[tokio::test]
async fn test_delete_team_repository_failures_do_not_publish_event() {
    let team_id = uuid::Uuid::from_u128(808);
    let owner = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();

    for failure_step in 0..2 {
        let mut repo =
            MockTeamRepository::new(Vec::new(), "Team", Arc::new(Mutex::new(Vec::new())));
        repo.team_members = vec![make_team_member(team_id, owner.as_ref(), TeamRole::Owner)];
        repo.fail_get_all_team_members = failure_step == 0;
        repo.fail_delete_team = failure_step == 1;
        let broker = RecordingEventBroker::default();
        let service = build_service_with_repo_and_broker(repo, broker.clone());

        assert!(
            service
                .delete_team(test_team_receipt::<OwnerTeamRole>(team_id, &owner))
                .await
                .is_err()
        );
        assert!(broker.events().is_empty());
    }
}

fn account_deletion_team(team_id: uuid::Uuid, owner: &MacroUserIdStr<'_>) -> Team {
    Team::new(
        team_id,
        "Team".to_string(),
        "team".to_string(),
        owner.clone().into_owned(),
        false,
        false,
    )
}

#[tokio::test]
async fn remove_user_from_all_teams_deletes_the_team_the_user_owns() {
    let team_id = uuid::Uuid::from_u128(809);
    let owner = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let member = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let mut repo = MockTeamRepository::new(Vec::new(), "Team", Arc::new(Mutex::new(Vec::new())));
    repo.user_teams = vec![account_deletion_team(team_id, &owner)];
    repo.team_members = vec![
        make_team_member(team_id, owner.as_ref(), TeamRole::Owner),
        make_team_member(team_id, member.as_ref(), TeamRole::Member),
    ];
    let delete_team_calls = repo.delete_team_calls.clone();
    let remove_user_calls = repo.remove_user_calls.clone();
    let broker = RecordingEventBroker::default();
    let service = build_service_with_repo_and_broker(repo, broker.clone());

    service.remove_user_from_all_teams(&owner).await.unwrap();

    assert_eq!(*delete_team_calls.lock().unwrap(), vec![team_id]);
    assert_eq!(*remove_user_calls.lock().unwrap(), 0);
    let events = broker.events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].envelope["event_type"], "team.deleted");
    let metadata = &events[0].envelope["metadata"];
    assert_eq!(metadata["actor_user_id"], owner.as_ref());
    assert_eq!(
        metadata["member_user_ids"],
        serde_json::json!([owner.as_ref(), member.as_ref()])
    );
}

#[tokio::test]
async fn remove_user_from_all_teams_leaves_the_team_the_user_belongs_to() {
    let team_id = uuid::Uuid::from_u128(810);
    let owner = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let member = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let mut repo = MockTeamRepository::new(Vec::new(), "Team", Arc::new(Mutex::new(Vec::new())));
    repo.user_teams = vec![account_deletion_team(team_id, &owner)];
    repo.removed_member = Some(make_team_member(team_id, member.as_ref(), TeamRole::Member));
    let delete_team_calls = repo.delete_team_calls.clone();
    let remove_user_calls = repo.remove_user_calls.clone();
    let broker = RecordingEventBroker::default();
    let service = build_service_with_repo_and_broker(repo, broker.clone());

    service.remove_user_from_all_teams(&member).await.unwrap();

    assert!(delete_team_calls.lock().unwrap().is_empty());
    assert_eq!(*remove_user_calls.lock().unwrap(), 1);
    let events = broker.events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].envelope["event_type"], "team.member_removed");
    let metadata = &events[0].envelope["metadata"];
    assert_eq!(metadata["member_id"], member.as_ref());
    assert_eq!(metadata["removed_by"], member.as_ref());
}

#[tokio::test]
async fn remove_user_from_all_teams_treats_a_vanished_membership_as_left() {
    let team_id = uuid::Uuid::from_u128(812);
    let owner = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let member = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let mut repo = MockTeamRepository::new(Vec::new(), "Team", Arc::new(Mutex::new(Vec::new())));
    repo.user_teams = vec![account_deletion_team(team_id, &owner)];
    // No `removed_member`: the repository reports the user is no longer on the team.
    let remove_user_calls = repo.remove_user_calls.clone();
    let broker = RecordingEventBroker::default();
    let service = build_service_with_repo_and_broker(repo, broker.clone());

    service.remove_user_from_all_teams(&member).await.unwrap();

    assert_eq!(*remove_user_calls.lock().unwrap(), 1);
    assert!(broker.events().is_empty());
}

#[tokio::test]
async fn remove_user_from_all_teams_without_a_team_changes_nothing() {
    let user = MacroUserIdStr::parse_from_str("macro|solo@example.com").unwrap();
    let repo = MockTeamRepository::new(Vec::new(), "Team", Arc::new(Mutex::new(Vec::new())));
    let delete_team_calls = repo.delete_team_calls.clone();
    let remove_user_calls = repo.remove_user_calls.clone();
    let broker = RecordingEventBroker::default();
    let service = build_service_with_repo_and_broker(repo, broker.clone());

    service.remove_user_from_all_teams(&user).await.unwrap();

    assert!(delete_team_calls.lock().unwrap().is_empty());
    assert_eq!(*remove_user_calls.lock().unwrap(), 0);
    assert!(broker.events().is_empty());
}

#[tokio::test]
async fn remove_user_from_all_teams_surfaces_owned_team_deletion_failures() {
    let team_id = uuid::Uuid::from_u128(811);
    let owner = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let mut repo = MockTeamRepository::new(Vec::new(), "Team", Arc::new(Mutex::new(Vec::new())));
    repo.user_teams = vec![account_deletion_team(team_id, &owner)];
    repo.team_members = vec![make_team_member(team_id, owner.as_ref(), TeamRole::Owner)];
    repo.fail_delete_team = true;
    let broker = RecordingEventBroker::default();
    let service = build_service_with_repo_and_broker(repo, broker.clone());

    assert!(matches!(
        service.remove_user_from_all_teams(&owner).await,
        Err(RemoveUserFromAllTeamsError::DeleteTeam(_))
    ));
    assert!(broker.events().is_empty());
}

#[tokio::test]
async fn join_team_enterprise_bypasses_billing_and_preserves_membership_side_effects() {
    let team_id = uuid::Uuid::from_u128(45);
    let invite_id = uuid::Uuid::from_u128(450);
    let user_id = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let team_repository = make_enterprise_join_team_repository(team_id, invite_id, &user_id);
    let channels_repository = RecordingChannelService::default();
    let roles_service = MockUserRolesAndPermissionsService::default();
    let crm_enqueuer = RecordingCrmEnqueuer::default();
    let events = Arc::new(Mutex::new(Vec::new()));

    let service = TeamServiceImpl::new_with_analytics(
        team_repository.clone(),
        channels_repository.clone(),
        roles_service.clone(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        crm_enqueuer.clone(),
        NoOpTeamCrmSettingsRepository,
        MockTeamAnalytics::new(events.clone()),
    );

    let member = service.join_team(&invite_id, &user_id).await.unwrap();

    assert_eq!(member.team_id, team_id);
    assert_eq!(member.user_id, user_id);
    assert_eq!(*team_repository.rollback_accept_calls.lock().unwrap(), 0);
    assert_eq!(
        *roles_service.upsert_calls.lock().unwrap(),
        vec![(
            user_id.as_ref().to_string(),
            vec![RoleId::TeamSubscriber, RoleId::SubOpus]
        )]
    );
    assert!(roles_service.remove_calls.lock().unwrap().is_empty());
    assert_eq!(
        *channels_repository.auto_join_calls.lock().unwrap(),
        vec![(team_id, user_id.as_ref().to_string())]
    );
    assert!(channels_repository.leave_calls.lock().unwrap().is_empty());
    assert_eq!(
        *crm_enqueuer.populated.lock().unwrap(),
        vec![user_id.as_ref().to_string()]
    );
    assert_eq!(
        *events.lock().unwrap(),
        vec![TeamAnalyticsEvent::TeamJoined {
            team_id,
            team_invite_id: invite_id,
            member_id: user_id.clone().into_owned(),
            role: TeamRole::Member,
        }]
    );
}

#[tokio::test]
async fn join_team_enterprise_rolls_back_accepted_invite_when_role_assignment_fails() {
    let team_id = uuid::Uuid::from_u128(46);
    let invite_id = uuid::Uuid::from_u128(460);
    let user_id = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let team_repository = make_enterprise_join_team_repository(team_id, invite_id, &user_id);
    let channels_repository = RecordingChannelService::default();
    let roles_service = MockUserRolesAndPermissionsService {
        fail_upsert: true,
        ..Default::default()
    };
    let crm_enqueuer = RecordingCrmEnqueuer::default();
    let events = Arc::new(Mutex::new(Vec::new()));

    let service = TeamServiceImpl::new_with_analytics(
        team_repository.clone(),
        channels_repository.clone(),
        roles_service.clone(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        crm_enqueuer.clone(),
        NoOpTeamCrmSettingsRepository,
        MockTeamAnalytics::new(events.clone()),
    );

    let error = service.join_team(&invite_id, &user_id).await.unwrap_err();

    assert!(matches!(error, JoinTeamError::AddRolesToUserError(_)));
    assert_eq!(*team_repository.rollback_accept_calls.lock().unwrap(), 1);
    assert_eq!(roles_service.upsert_calls.lock().unwrap().len(), 1);
    assert!(roles_service.remove_calls.lock().unwrap().is_empty());
    assert!(
        channels_repository
            .auto_join_calls
            .lock()
            .unwrap()
            .is_empty()
    );
    assert!(crm_enqueuer.populated.lock().unwrap().is_empty());
    assert!(events.lock().unwrap().is_empty());
}

#[tokio::test]
async fn join_team_enterprise_rolls_back_roles_and_invite_when_channel_add_fails() {
    let team_id = uuid::Uuid::from_u128(47);
    let invite_id = uuid::Uuid::from_u128(470);
    let user_id = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let team_repository = make_enterprise_join_team_repository(team_id, invite_id, &user_id);
    let channels_repository = RecordingChannelService {
        fail_auto_join: true,
        ..Default::default()
    };
    let roles_service = MockUserRolesAndPermissionsService::default();
    let crm_enqueuer = RecordingCrmEnqueuer::default();
    let events = Arc::new(Mutex::new(Vec::new()));

    let service = TeamServiceImpl::new_with_analytics(
        team_repository.clone(),
        channels_repository.clone(),
        roles_service.clone(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        crm_enqueuer.clone(),
        NoOpTeamCrmSettingsRepository,
        MockTeamAnalytics::new(events.clone()),
    );

    let error = service.join_team(&invite_id, &user_id).await.unwrap_err();

    assert!(matches!(error, JoinTeamError::TeamError(_)));
    assert_eq!(*team_repository.rollback_accept_calls.lock().unwrap(), 1);
    assert_eq!(roles_service.upsert_calls.lock().unwrap().len(), 1);
    assert_eq!(roles_service.remove_calls.lock().unwrap().len(), 1);
    assert_eq!(
        *channels_repository.auto_join_calls.lock().unwrap(),
        vec![(team_id, user_id.as_ref().to_string())]
    );
    assert!(crm_enqueuer.populated.lock().unwrap().is_empty());
    assert!(events.lock().unwrap().is_empty());
}

#[tokio::test]
async fn team_analytics_join_team_emits_joined_event_with_team_id() {
    let team_id = uuid::Uuid::from_u128(321);
    let invite_id = uuid::Uuid::from_u128(322);
    let user_id = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>> = Arc::new(Mutex::new(Vec::new()));

    let mut team_repo = MockTeamRepository::new(Vec::new(), "Test Team", mark_sent_calls);
    team_repo.accepted_invite = Some(make_accepted_invite(team_id, invite_id, &user_id));
    let events = Arc::new(Mutex::new(Vec::new()));
    let service = build_service_with_analytics(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        MockTeamAnalytics::new(events.clone()),
    );

    service.join_team(&invite_id, &user_id).await.unwrap();

    let events = events.lock().unwrap();
    assert_eq!(events.len(), 1);
    match &events[0] {
        TeamAnalyticsEvent::TeamJoined {
            team_id: event_team_id,
            team_invite_id,
            member_id,
            role,
        } => {
            assert_eq!(*event_team_id, team_id);
            assert_eq!(*team_invite_id, invite_id);
            assert_eq!(member_id.as_ref(), user_id.as_ref());
            assert_eq!(*role, TeamRole::Member);
        }
        event => panic!("unexpected event: {event:?}"),
    }
}

#[tokio::test]
async fn team_event_invite_join_uses_accepted_invite_snapshot() {
    let team_id = uuid::Uuid::from_u128(333);
    let invite_id = uuid::Uuid::from_u128(334);
    let user_id = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let team_repository = make_enterprise_join_team_repository(team_id, invite_id, &user_id);
    let event_broker = RecordingEventBroker::default();
    let service = TeamServiceImpl::new(
        team_repository,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        RecordingCrmEnqueuer::failing(),
        NoOpTeamCrmSettingsRepository,
    )
    .with_contacts_enqueuer(RecordingContactsEnqueuer::failing())
    .with_event_broker(event_broker.clone());

    service.join_team(&invite_id, &user_id).await.unwrap();

    let events = event_broker.events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].topic, "macro.teams");
    assert_eq!(events[0].key, team_id.to_string());
    assert_eq!(events[0].envelope["event_type"], "team.member_joined");
    let metadata = &events[0].envelope["metadata"];
    assert_eq!(metadata["team_id"], team_id.to_string());
    assert_eq!(metadata["member_id"], user_id.as_ref());
    assert_eq!(metadata["teammate_ids"], serde_json::json!([]));
    assert_eq!(metadata["role"], "member");
    assert_eq!(metadata["join_method"]["type"], "invite_accepted");
    assert_eq!(metadata["join_method"]["invite_id"], invite_id.to_string());
    assert_eq!(
        metadata["join_method"]["invited_by"],
        "macro|owner@example.com"
    );
}

#[tokio::test]
async fn accepting_an_invite_rewards_the_inviter_once_per_invite() {
    let team_id = uuid::Uuid::from_u128(335);
    let invite_id = uuid::Uuid::from_u128(336);
    let user_id = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let team_repository = make_enterprise_join_team_repository(team_id, invite_id, &user_id);
    let rewarder = Arc::new(RecordingInviteRewarder::default());
    let service = TeamServiceImpl::new(
        team_repository,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    )
    .with_invite_rewarder(rewarder.clone());

    service.join_team(&invite_id, &user_id).await.unwrap();

    let events = rewarder.events.lock().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].inviter.as_ref(), "macro|owner@example.com");
    assert_eq!(events[0].joined, user_id);
    assert_eq!(events[0].event_key, format!("team-invite:{invite_id}"));
}

#[tokio::test]
async fn team_analytics_remove_user_from_team_emits_left_event_with_team_id() {
    let team_id = uuid::Uuid::from_u128(331);
    let owner_id = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let member_id = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>> = Arc::new(Mutex::new(Vec::new()));

    let mut team_repo = MockTeamRepository::new(Vec::new(), "Test Team", mark_sent_calls);
    team_repo.removed_member = Some(TeamMember {
        team_id,
        user_id: member_id.clone().into_owned(),
        role: TeamRole::Admin,
        plan: SeatPlan::Premium,
    });
    let events = Arc::new(Mutex::new(Vec::new()));
    let service = build_service_with_analytics(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        MockTeamAnalytics::new(events.clone()),
    );

    service
        .remove_user_from_team(
            test_team_receipt::<AdminTeamRole>(team_id, &owner_id),
            &member_id,
        )
        .await
        .unwrap();

    let events = events.lock().unwrap();
    assert_eq!(events.len(), 1);
    match &events[0] {
        TeamAnalyticsEvent::TeamLeft {
            team_id: event_team_id,
            member_id: event_member_id,
            removed_by_id,
            role,
        } => {
            assert_eq!(*event_team_id, team_id);
            assert_eq!(event_member_id.as_ref(), member_id.as_ref());
            assert_eq!(removed_by_id.as_ref(), owner_id.as_ref());
            assert_eq!(*role, TeamRole::Admin);
        }
        event => panic!("unexpected event: {event:?}"),
    }
}

#[tokio::test]
async fn team_event_self_service_removal_uses_member_as_actor_and_previous_role() {
    let team_id = uuid::Uuid::from_u128(335);
    let member_id = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let team_repository =
        make_enterprise_remove_user_repository(team_id, &member_id, TeamRole::Admin);
    let event_broker = RecordingEventBroker::default();
    let service = TeamServiceImpl::new(
        team_repository,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        RecordingCrmEnqueuer::failing(),
        NoOpTeamCrmSettingsRepository,
    )
    .with_event_broker(event_broker.clone());

    service
        .remove_user_from_team(
            test_team_receipt::<AdminTeamRole>(team_id, &member_id),
            &member_id,
        )
        .await
        .unwrap();

    let events = event_broker.events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].envelope["event_type"], "team.member_removed");
    let metadata = &events[0].envelope["metadata"];
    assert_eq!(metadata["team_id"], team_id.to_string());
    assert_eq!(metadata["member_id"], member_id.as_ref());
    assert_eq!(metadata["removed_by"], member_id.as_ref());
    assert_eq!(metadata["role"], "admin");
}

#[tokio::test]
async fn test_join_team_rolls_back_customer_roles_and_accept_when_channel_add_fails() {
    let team_id = uuid::Uuid::from_u128(1);
    let invite_id = uuid::Uuid::from_u128(2);
    let user_id = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>> = Arc::new(Mutex::new(Vec::new()));

    let mut team_repo = MockTeamRepository::new(Vec::new(), "Test Team", mark_sent_calls);
    team_repo.accepted_invite = Some(make_accepted_invite(team_id, invite_id, &user_id));
    let rollback_accept_calls = team_repo.rollback_accept_calls.clone();
    let channels_repo = RecordingChannelService {
        fail_auto_join: true,
        ..Default::default()
    };
    let roles_service = MockUserRolesAndPermissionsService::default();
    let upsert_role_calls = roles_service.upsert_calls.clone();
    let remove_role_calls = roles_service.remove_calls.clone();

    let service = TeamServiceImpl::new(
        team_repo,
        channels_repo,
        roles_service,
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    );

    let err = service.join_team(&invite_id, &user_id).await.err().unwrap();

    assert!(matches!(err, JoinTeamError::TeamError(_)));
    assert_eq!(*rollback_accept_calls.lock().unwrap(), 1);
    assert_eq!(upsert_role_calls.lock().unwrap().len(), 1);
    assert_eq!(remove_role_calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn team_analytics_join_team_does_not_emit_when_join_is_rolled_back() {
    let team_id = uuid::Uuid::from_u128(323);
    let invite_id = uuid::Uuid::from_u128(324);
    let user_id = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>> = Arc::new(Mutex::new(Vec::new()));

    let mut team_repo = MockTeamRepository::new(Vec::new(), "Test Team", mark_sent_calls);
    team_repo.accepted_invite = Some(make_accepted_invite(team_id, invite_id, &user_id));
    let channels_repo = RecordingChannelService {
        fail_auto_join: true,
        ..Default::default()
    };
    let events = Arc::new(Mutex::new(Vec::new()));
    let service = build_service_with_analytics(
        team_repo,
        channels_repo,
        MockUserRolesAndPermissionsService::default(),
        MockTeamAnalytics::new(events.clone()),
    );

    let err = service.join_team(&invite_id, &user_id).await.err().unwrap();

    assert!(matches!(err, JoinTeamError::TeamError(_)));
    assert!(events.lock().unwrap().is_empty());
}

#[tokio::test]
async fn test_remove_user_from_team_rolls_back_customer_and_remove_when_channel_remove_fails() {
    let team_id = uuid::Uuid::from_u128(1);
    let owner_id = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let member_id = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>> = Arc::new(Mutex::new(Vec::new()));

    let mut team_repo = MockTeamRepository::new(Vec::new(), "Test Team", mark_sent_calls);
    team_repo.removed_member = Some(TeamMember {
        team_id,
        user_id: member_id.clone().into_owned(),
        role: TeamRole::Member,
        plan: SeatPlan::Premium,
    });
    let rollback_remove_calls = team_repo.rollback_remove_calls.clone();
    team_repo.removed_member_crm_access = false;
    let rolled_back_crm_access = team_repo.rolled_back_crm_access.clone();
    let channels_repo = RecordingChannelService {
        fail_leave: true,
        ..Default::default()
    };
    let roles_service = MockUserRolesAndPermissionsService::default();
    let remove_role_calls = roles_service.remove_calls.clone();

    let service = TeamServiceImpl::new(
        team_repo,
        channels_repo,
        roles_service,
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    );

    let err = service
        .remove_user_from_team(
            test_team_receipt::<AdminTeamRole>(team_id, &owner_id),
            &member_id,
        )
        .await
        .err()
        .unwrap();

    assert!(matches!(err, RemoveUserFromTeamError::TeamError(_)));
    assert_eq!(*rollback_remove_calls.lock().unwrap(), 1);
    assert_eq!(*rolled_back_crm_access.lock().unwrap(), vec![false]);
    assert!(remove_role_calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn team_analytics_remove_user_from_team_does_not_emit_when_remove_is_rolled_back() {
    let team_id = uuid::Uuid::from_u128(332);
    let owner_id = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let member_id = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>> = Arc::new(Mutex::new(Vec::new()));

    let mut team_repo = MockTeamRepository::new(Vec::new(), "Test Team", mark_sent_calls);
    team_repo.removed_member = Some(TeamMember {
        team_id,
        user_id: member_id.clone().into_owned(),
        role: TeamRole::Member,
        plan: SeatPlan::Premium,
    });
    let channels_repo = RecordingChannelService {
        fail_leave: true,
        ..Default::default()
    };
    let events = Arc::new(Mutex::new(Vec::new()));
    let service = build_service_with_analytics(
        team_repo,
        channels_repo,
        MockUserRolesAndPermissionsService::default(),
        MockTeamAnalytics::new(events.clone()),
    );

    let err = service
        .remove_user_from_team(
            test_team_receipt::<AdminTeamRole>(team_id, &owner_id),
            &member_id,
        )
        .await
        .err()
        .unwrap();

    assert!(matches!(err, RemoveUserFromTeamError::TeamError(_)));
    assert!(events.lock().unwrap().is_empty());
}

#[tokio::test]
async fn test_try_join_team_by_domain_no_matching_team_returns_none() {
    let user_id = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>> = Arc::new(Mutex::new(Vec::new()));

    let team_repo = MockTeamRepository::new(Vec::new(), "Test Team", mark_sent_calls);

    let service = TeamServiceImpl::new(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    );

    let member = service.try_join_team_by_domain(&user_id).await.unwrap();

    assert!(member.is_none());
}

#[tokio::test]
async fn test_try_join_team_by_domain_adds_member_directly() {
    let team_id = uuid::Uuid::from_u128(77);
    let user_id = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>> = Arc::new(Mutex::new(Vec::new()));

    let mut team_repo = MockTeamRepository::new(Vec::new(), "Test Team", mark_sent_calls);
    team_repo.team_id_for_domain = Some(team_id);
    team_repo.add_user_to_team_result = Some(make_team_member(
        team_id,
        "macro|member@example.com",
        TeamRole::Member,
    ));
    let remove_user_calls = team_repo.remove_user_calls.clone();

    let channels_repo = RecordingChannelService::default();
    let add_channel_calls = channels_repo.auto_join_calls.clone();
    let roles_service = MockUserRolesAndPermissionsService::default();
    let upsert_role_calls = roles_service.upsert_calls.clone();

    let service = TeamServiceImpl::new(
        team_repo,
        channels_repo,
        roles_service,
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    );

    let member = service
        .try_join_team_by_domain(&user_id)
        .await
        .unwrap()
        .expect("user should have been auto-joined");

    assert_eq!(member.team_id, team_id);
    assert_eq!(member.user_id.as_ref(), user_id.as_ref());
    assert_eq!(member.role, TeamRole::Member);
    assert_eq!(
        *add_channel_calls.lock().unwrap(),
        vec![(team_id, user_id.as_ref().to_string())]
    );
    assert_eq!(upsert_role_calls.lock().unwrap().len(), 1);
    assert_eq!(*remove_user_calls.lock().unwrap(), 0);
}

#[tokio::test]
async fn test_try_join_team_by_domain_returns_none_when_already_member() {
    let team_id = uuid::Uuid::from_u128(78);
    let user_id = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>> = Arc::new(Mutex::new(Vec::new()));

    // add_user_to_team returns None: the user is already on the team.
    let mut team_repo = MockTeamRepository::new(Vec::new(), "Test Team", mark_sent_calls);
    team_repo.team_id_for_domain = Some(team_id);
    team_repo.add_user_to_team_result = None;

    let event_broker = RecordingEventBroker::default();
    let service = TeamServiceImpl::new(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    )
    .with_event_broker(event_broker.clone());

    let member = service.try_join_team_by_domain(&user_id).await.unwrap();

    assert!(member.is_none());
    assert!(event_broker.events().is_empty());
}

#[tokio::test]
async fn test_try_join_team_by_domain_paid_team_joins_past_former_plan_limit() {
    let team_id = uuid::Uuid::from_u128(79);
    let user_id = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>> = Arc::new(Mutex::new(Vec::new()));

    let mut team_repo = MockTeamRepository::new(Vec::new(), "Test Team", mark_sent_calls);
    team_repo.team_id_for_domain = Some(team_id);
    team_repo.add_user_to_team_result = Some(make_team_member(
        team_id,
        "macro|member@example.com",
        TeamRole::Member,
    ));
    team_repo.team_plan = Some(TeamPlan::Idea);
    team_repo.seat_count = FORMER_IDEA_MEMBER_LIMIT;

    let event_broker = RecordingEventBroker::default();
    let service = TeamServiceImpl::new(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    )
    .with_event_broker(event_broker.clone());

    let member = service.try_join_team_by_domain(&user_id).await.unwrap();

    assert_eq!(member.unwrap().team_id, team_id);
    let events = event_broker.events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].envelope["event_type"], "team.member_joined");
    assert_eq!(
        events[0].envelope["metadata"]["join_method"]["type"],
        "domain_auto_join"
    );
}

#[tokio::test]
async fn test_try_join_team_by_domain_rolls_back_membership_when_roles_fail() {
    let team_id = uuid::Uuid::from_u128(80);
    let user_id = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let mark_sent_calls: Arc<Mutex<Vec<Vec<uuid::Uuid>>>> = Arc::new(Mutex::new(Vec::new()));

    let member = make_team_member(team_id, "macro|member@example.com", TeamRole::Member);
    let mut team_repo = MockTeamRepository::new(Vec::new(), "Test Team", mark_sent_calls);
    team_repo.team_id_for_domain = Some(team_id);
    team_repo.add_user_to_team_result = Some(member.clone());
    // The rollback removes the freshly added member again.
    team_repo.removed_member = Some(member);
    let remove_user_calls = team_repo.remove_user_calls.clone();

    let roles_service = MockUserRolesAndPermissionsService {
        fail_upsert: true,
        ..Default::default()
    };

    let event_broker = RecordingEventBroker::default();
    let service = TeamServiceImpl::new(
        team_repo,
        RecordingChannelService::default(),
        roles_service,
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    )
    .with_event_broker(event_broker.clone());

    let err = service
        .try_join_team_by_domain(&user_id)
        .await
        .err()
        .unwrap();

    assert!(matches!(
        err,
        JoinTeamDirectlyError::JoinTeamError(JoinTeamError::AddRolesToUserError(_))
    ));
    // The seat increment happened, was rolled back, and the membership
    // itself was removed again.
    assert_eq!(*remove_user_calls.lock().unwrap(), 1);
    assert!(event_broker.events().is_empty());
}

#[tokio::test]
async fn try_join_team_by_domain_enterprise_bypasses_billing_and_preserves_side_effects() {
    let team_id = uuid::Uuid::from_u128(81);
    let user_id = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let team_repository = make_enterprise_domain_join_team_repository(team_id, &user_id);
    let channels_repository = RecordingChannelService::default();
    let roles_service = MockUserRolesAndPermissionsService::default();
    let crm_enqueuer = RecordingCrmEnqueuer::default();
    let events = Arc::new(Mutex::new(Vec::new()));

    let event_broker = RecordingEventBroker::default();
    let service = TeamServiceImpl::new_with_analytics(
        team_repository.clone(),
        channels_repository.clone(),
        roles_service.clone(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        crm_enqueuer.clone(),
        NoOpTeamCrmSettingsRepository,
        MockTeamAnalytics::new(events.clone()),
    )
    .with_event_broker(event_broker.clone());

    let member = service
        .try_join_team_by_domain(&user_id)
        .await
        .unwrap()
        .expect("enterprise user should have been auto-joined");

    assert_eq!(member.team_id, team_id);
    assert_eq!(member.user_id, user_id);
    assert_eq!(member.role, TeamRole::Member);
    assert_eq!(*team_repository.add_user_to_team_calls.lock().unwrap(), 1);
    assert_eq!(*team_repository.remove_user_calls.lock().unwrap(), 0);
    assert_eq!(
        *roles_service.upsert_calls.lock().unwrap(),
        vec![(
            user_id.as_ref().to_string(),
            vec![RoleId::TeamSubscriber, RoleId::SubOpus]
        )]
    );
    assert!(roles_service.remove_calls.lock().unwrap().is_empty());
    assert_eq!(
        *channels_repository.auto_join_calls.lock().unwrap(),
        vec![(team_id, user_id.as_ref().to_string())]
    );
    assert!(channels_repository.leave_calls.lock().unwrap().is_empty());
    assert_eq!(
        *crm_enqueuer.populated.lock().unwrap(),
        vec![user_id.as_ref().to_string()]
    );
    assert!(events.lock().unwrap().is_empty());
    let published_events = event_broker.events();
    assert_eq!(published_events.len(), 1);
    assert_eq!(
        published_events[0].envelope["event_type"],
        "team.member_joined"
    );
    let metadata = &published_events[0].envelope["metadata"];
    assert_eq!(metadata["team_id"], team_id.to_string());
    assert_eq!(metadata["member_id"], user_id.as_ref());
    assert_eq!(metadata["teammate_ids"], serde_json::json!([]));
    assert_eq!(metadata["role"], "member");
    assert_eq!(metadata["join_method"]["type"], "domain_auto_join");
}

#[tokio::test]
async fn try_join_team_by_domain_enterprise_joins_past_former_plan_limit() {
    let team_id = uuid::Uuid::from_u128(82);
    let user_id = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let mut team_repository = make_enterprise_domain_join_team_repository(team_id, &user_id);
    team_repository.team_plan = Some(TeamPlan::Idea);
    team_repository.seat_count = FORMER_IDEA_MEMBER_LIMIT;
    let channels_repository = RecordingChannelService::default();
    let roles_service = MockUserRolesAndPermissionsService::default();
    let crm_enqueuer = RecordingCrmEnqueuer::default();
    let events = Arc::new(Mutex::new(Vec::new()));

    let service = TeamServiceImpl::new_with_analytics(
        team_repository.clone(),
        channels_repository.clone(),
        roles_service.clone(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        crm_enqueuer.clone(),
        NoOpTeamCrmSettingsRepository,
        MockTeamAnalytics::new(events.clone()),
    );

    let member = service.try_join_team_by_domain(&user_id).await.unwrap();

    assert_eq!(member.unwrap().team_id, team_id);
    assert_eq!(*team_repository.add_user_to_team_calls.lock().unwrap(), 1);
    assert_eq!(*team_repository.remove_user_calls.lock().unwrap(), 0);
    assert_eq!(roles_service.upsert_calls.lock().unwrap().len(), 1);
    assert_eq!(
        *channels_repository.auto_join_calls.lock().unwrap(),
        vec![(team_id, user_id.as_ref().to_string())]
    );
    assert_eq!(
        *crm_enqueuer.populated.lock().unwrap(),
        vec![user_id.as_ref().to_string()]
    );
    assert!(events.lock().unwrap().is_empty());
}

#[tokio::test]
async fn try_join_team_by_domain_enterprise_rolls_back_membership_when_roles_fail() {
    let team_id = uuid::Uuid::from_u128(83);
    let user_id = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let team_repository = make_enterprise_domain_join_team_repository(team_id, &user_id);
    let channels_repository = RecordingChannelService::default();
    let roles_service = MockUserRolesAndPermissionsService {
        fail_upsert: true,
        ..Default::default()
    };
    let crm_enqueuer = RecordingCrmEnqueuer::default();
    let events = Arc::new(Mutex::new(Vec::new()));

    let service = TeamServiceImpl::new_with_analytics(
        team_repository.clone(),
        channels_repository.clone(),
        roles_service.clone(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        crm_enqueuer.clone(),
        NoOpTeamCrmSettingsRepository,
        MockTeamAnalytics::new(events.clone()),
    );

    let error = service.try_join_team_by_domain(&user_id).await.unwrap_err();

    assert!(matches!(
        error,
        JoinTeamDirectlyError::JoinTeamError(JoinTeamError::AddRolesToUserError(_))
    ));
    assert_eq!(*team_repository.add_user_to_team_calls.lock().unwrap(), 1);
    assert_eq!(*team_repository.remove_user_calls.lock().unwrap(), 1);
    assert_eq!(roles_service.upsert_calls.lock().unwrap().len(), 1);
    assert!(roles_service.remove_calls.lock().unwrap().is_empty());
    assert!(
        channels_repository
            .auto_join_calls
            .lock()
            .unwrap()
            .is_empty()
    );
    assert!(crm_enqueuer.populated.lock().unwrap().is_empty());
    assert!(events.lock().unwrap().is_empty());
}

#[tokio::test]
async fn try_join_team_by_domain_enterprise_rolls_back_roles_when_channels_fail() {
    let team_id = uuid::Uuid::from_u128(84);
    let user_id = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let team_repository = make_enterprise_domain_join_team_repository(team_id, &user_id);
    let channels_repository = RecordingChannelService {
        fail_auto_join: true,
        ..Default::default()
    };
    let roles_service = MockUserRolesAndPermissionsService::default();
    let crm_enqueuer = RecordingCrmEnqueuer::default();
    let events = Arc::new(Mutex::new(Vec::new()));

    let service = TeamServiceImpl::new_with_analytics(
        team_repository.clone(),
        channels_repository.clone(),
        roles_service.clone(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        crm_enqueuer.clone(),
        NoOpTeamCrmSettingsRepository,
        MockTeamAnalytics::new(events.clone()),
    );

    let error = service.try_join_team_by_domain(&user_id).await.unwrap_err();

    assert!(matches!(
        error,
        JoinTeamDirectlyError::JoinTeamError(JoinTeamError::TeamError(_))
    ));
    assert_eq!(*team_repository.add_user_to_team_calls.lock().unwrap(), 1);
    assert_eq!(*team_repository.remove_user_calls.lock().unwrap(), 1);
    assert_eq!(roles_service.upsert_calls.lock().unwrap().len(), 1);
    assert_eq!(roles_service.remove_calls.lock().unwrap().len(), 1);
    assert_eq!(
        *channels_repository.auto_join_calls.lock().unwrap(),
        vec![(team_id, user_id.as_ref().to_string())]
    );
    assert!(crm_enqueuer.populated.lock().unwrap().is_empty());
    assert!(events.lock().unwrap().is_empty());
}

#[tokio::test]
async fn remove_user_from_team_enterprise_bypasses_billing_and_preserves_side_effects() {
    let team_id = uuid::Uuid::from_u128(91);
    let owner_id = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let member_id = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let team_repository =
        make_enterprise_remove_user_repository(team_id, &member_id, TeamRole::Admin);
    let channels_repository = RecordingChannelService::default();
    let roles_service = MockUserRolesAndPermissionsService::default();
    let crm_enqueuer = RecordingCrmEnqueuer::default();
    let events = Arc::new(Mutex::new(Vec::new()));

    let event_broker = RecordingEventBroker::default();
    let service = TeamServiceImpl::new_with_analytics(
        team_repository.clone(),
        channels_repository.clone(),
        roles_service.clone(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        crm_enqueuer.clone(),
        NoOpTeamCrmSettingsRepository,
        MockTeamAnalytics::new(events.clone()),
    )
    .with_event_broker(event_broker.clone());

    service
        .remove_user_from_team(
            test_team_receipt::<AdminTeamRole>(team_id, &owner_id),
            &member_id,
        )
        .await
        .unwrap();

    assert_eq!(*team_repository.remove_user_calls.lock().unwrap(), 1);
    assert_eq!(*team_repository.rollback_remove_calls.lock().unwrap(), 0);
    assert_eq!(
        *channels_repository.leave_calls.lock().unwrap(),
        vec![(team_id, member_id.as_ref().to_string())]
    );
    assert!(
        channels_repository
            .auto_join_calls
            .lock()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        *roles_service.remove_calls.lock().unwrap(),
        vec![(
            member_id.as_ref().to_string(),
            vec![
                RoleId::TeamSubscriber,
                RoleId::SubOpus,
                RoleId::SubBusiness,
                RoleId::SubMax
            ]
        )]
    );
    assert_eq!(
        *crm_enqueuer.depopulated.lock().unwrap(),
        vec![(team_id, member_id.as_ref().to_string())]
    );
    assert_eq!(
        *events.lock().unwrap(),
        vec![TeamAnalyticsEvent::TeamLeft {
            team_id,
            member_id: member_id.clone().into_owned(),
            removed_by_id: owner_id.clone().into_owned(),
            role: TeamRole::Admin,
        }]
    );
    let published_events = event_broker.events();
    assert_eq!(published_events.len(), 1);
    assert_eq!(
        published_events[0].envelope["event_type"],
        "team.member_removed"
    );
    let metadata = &published_events[0].envelope["metadata"];
    assert_eq!(metadata["member_id"], member_id.as_ref());
    assert_eq!(metadata["removed_by"], owner_id.as_ref());
    assert_eq!(metadata["role"], "admin");
}

#[tokio::test]
async fn remove_user_from_team_enterprise_rolls_back_membership_when_channel_removal_fails() {
    let team_id = uuid::Uuid::from_u128(92);
    let owner_id = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let member_id = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let team_repository =
        make_enterprise_remove_user_repository(team_id, &member_id, TeamRole::Member);
    let channels_repository = RecordingChannelService {
        fail_leave: true,
        ..Default::default()
    };
    let roles_service = MockUserRolesAndPermissionsService::default();
    let crm_enqueuer = RecordingCrmEnqueuer::default();
    let events = Arc::new(Mutex::new(Vec::new()));

    let event_broker = RecordingEventBroker::default();
    let service = TeamServiceImpl::new_with_analytics(
        team_repository.clone(),
        channels_repository.clone(),
        roles_service.clone(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        crm_enqueuer.clone(),
        NoOpTeamCrmSettingsRepository,
        MockTeamAnalytics::new(events.clone()),
    )
    .with_event_broker(event_broker.clone());

    let error = service
        .remove_user_from_team(
            test_team_receipt::<AdminTeamRole>(team_id, &owner_id),
            &member_id,
        )
        .await
        .unwrap_err();

    assert!(matches!(error, RemoveUserFromTeamError::TeamError(_)));
    assert!(event_broker.events().is_empty());
    assert_eq!(*team_repository.remove_user_calls.lock().unwrap(), 1);
    assert_eq!(*team_repository.rollback_remove_calls.lock().unwrap(), 1);
    assert_eq!(
        *channels_repository.leave_calls.lock().unwrap(),
        vec![(team_id, member_id.as_ref().to_string())]
    );
    assert!(
        channels_repository
            .auto_join_calls
            .lock()
            .unwrap()
            .is_empty()
    );
    assert!(roles_service.remove_calls.lock().unwrap().is_empty());
    assert!(crm_enqueuer.depopulated.lock().unwrap().is_empty());
    assert!(events.lock().unwrap().is_empty());
}

#[tokio::test]
async fn remove_user_from_team_enterprise_rolls_back_membership_and_channels_when_role_removal_fails()
 {
    let team_id = uuid::Uuid::from_u128(93);
    let owner_id = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let member_id = MacroUserIdStr::parse_from_str("macro|member@example.com").unwrap();
    let team_repository =
        make_enterprise_remove_user_repository(team_id, &member_id, TeamRole::Member);
    let left_channel_ids = vec![uuid::Uuid::from_u128(9301), uuid::Uuid::from_u128(9302)];
    let channels_repository = RecordingChannelService {
        leave_channel_ids: left_channel_ids.clone(),
        fail_restore: true,
        ..Default::default()
    };
    let roles_service = MockUserRolesAndPermissionsService {
        fail_remove: true,
        ..Default::default()
    };
    let crm_enqueuer = RecordingCrmEnqueuer::default();
    let events = Arc::new(Mutex::new(Vec::new()));

    let service = TeamServiceImpl::new_with_analytics(
        team_repository.clone(),
        channels_repository.clone(),
        roles_service.clone(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        crm_enqueuer.clone(),
        NoOpTeamCrmSettingsRepository,
        MockTeamAnalytics::new(events.clone()),
    );

    let error = service
        .remove_user_from_team(
            test_team_receipt::<AdminTeamRole>(team_id, &owner_id),
            &member_id,
        )
        .await
        .unwrap_err();

    assert!(matches!(
        error,
        RemoveUserFromTeamError::RemoveRolesFromUserError(_)
    ));
    assert_eq!(*team_repository.remove_user_calls.lock().unwrap(), 1);
    assert_eq!(*team_repository.rollback_remove_calls.lock().unwrap(), 1);
    assert_eq!(
        *channels_repository.leave_calls.lock().unwrap(),
        vec![(team_id, member_id.as_ref().to_string())]
    );
    assert!(
        channels_repository
            .auto_join_calls
            .lock()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        *channels_repository.restore_calls.lock().unwrap(),
        vec![(member_id.as_ref().to_string(), left_channel_ids)]
    );
    assert_eq!(roles_service.remove_calls.lock().unwrap().len(), 1);
    assert!(crm_enqueuer.depopulated.lock().unwrap().is_empty());
    assert!(events.lock().unwrap().is_empty());
}

#[tokio::test]
async fn team_contacts_invite_join_enqueues_distinct_owner_and_member_edges() {
    let team_id = uuid::Uuid::from_u128(6001);
    let invite_id = uuid::Uuid::from_u128(6002);
    let owner_id = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let user_id = MacroUserIdStr::parse_from_str("macro|joining@example.com").unwrap();
    let first_teammate = "macro|first@example.com";
    let second_teammate = "macro|second@example.com";
    let team = Team::new(
        team_id,
        "Contacts Team".to_string(),
        "contacts-team".to_string(),
        owner_id.clone().into_owned(),
        false,
        true,
    );
    let team_repository = make_enterprise_join_team_repository(team_id, invite_id, &user_id)
        .with_team(team)
        .with_team_members(vec![
            make_team_member(team_id, owner_id.as_ref(), TeamRole::Owner),
            make_team_member(team_id, first_teammate, TeamRole::Member),
            make_team_member(team_id, first_teammate, TeamRole::Admin),
            make_team_member(team_id, second_teammate, TeamRole::Member),
            make_team_member(team_id, user_id.as_ref(), TeamRole::Member),
            make_team_member(team_id, user_id.as_ref(), TeamRole::Admin),
        ]);
    let contacts_enqueuer = RecordingContactsEnqueuer::default();
    let service = TeamServiceImpl::new(
        team_repository,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    )
    .with_contacts_enqueuer(contacts_enqueuer.clone());

    service.join_team(&invite_id, &user_id).await.unwrap();

    let batches = contacts_enqueuer.batches.lock().unwrap();
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0].len(), 3);
    assert_eq!(
        contact_connection_set(&batches[0]),
        HashSet::from([
            (user_id.as_ref().to_string(), owner_id.as_ref().to_string()),
            (user_id.as_ref().to_string(), first_teammate.to_string()),
            (user_id.as_ref().to_string(), second_teammate.to_string()),
        ])
    );
}

#[tokio::test]
async fn team_contacts_invite_join_swallows_enqueue_failure_without_rollback() {
    let team_id = uuid::Uuid::from_u128(6003);
    let invite_id = uuid::Uuid::from_u128(6004);
    let owner_id = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let user_id = MacroUserIdStr::parse_from_str("macro|joining@example.com").unwrap();
    let team = Team::new(
        team_id,
        "Contacts Team".to_string(),
        "contacts-team".to_string(),
        owner_id.into_owned(),
        false,
        true,
    );
    let team_repository =
        make_enterprise_join_team_repository(team_id, invite_id, &user_id).with_team(team);
    let contacts_enqueuer = RecordingContactsEnqueuer::failing();
    let service = TeamServiceImpl::new(
        team_repository.clone(),
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    )
    .with_contacts_enqueuer(contacts_enqueuer.clone());

    let member = service.join_team(&invite_id, &user_id).await.unwrap();

    assert_eq!(member.user_id, user_id);
    assert_eq!(*team_repository.rollback_accept_calls.lock().unwrap(), 0);
    assert_eq!(contacts_enqueuer.batches.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn team_contacts_invite_join_swallows_roster_failure() {
    let team_id = uuid::Uuid::from_u128(6005);
    let invite_id = uuid::Uuid::from_u128(6006);
    let user_id = MacroUserIdStr::parse_from_str("macro|joining@example.com").unwrap();
    let team_repository = make_enterprise_join_team_repository(team_id, invite_id, &user_id);
    let contacts_enqueuer = RecordingContactsEnqueuer::default();
    let service = TeamServiceImpl::new(
        team_repository.clone(),
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    )
    .with_contacts_enqueuer(contacts_enqueuer.clone());

    let member = service.join_team(&invite_id, &user_id).await.unwrap();

    assert_eq!(member.user_id, user_id);
    assert_eq!(*team_repository.get_team_by_id_calls.lock().unwrap(), 1);
    assert_eq!(*team_repository.rollback_accept_calls.lock().unwrap(), 0);
    assert!(contacts_enqueuer.batches.lock().unwrap().is_empty());
}

#[tokio::test]
async fn team_contacts_invite_join_skips_empty_connection_batch() {
    let team_id = uuid::Uuid::from_u128(6007);
    let invite_id = uuid::Uuid::from_u128(6008);
    let user_id = MacroUserIdStr::parse_from_str("macro|joining@example.com").unwrap();
    let team = Team::new(
        team_id,
        "Contacts Team".to_string(),
        "contacts-team".to_string(),
        user_id.clone().into_owned(),
        false,
        true,
    );
    let team_repository =
        make_enterprise_join_team_repository(team_id, invite_id, &user_id).with_team(team);
    let contacts_enqueuer = RecordingContactsEnqueuer::default();
    let service = TeamServiceImpl::new(
        team_repository,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    )
    .with_contacts_enqueuer(contacts_enqueuer.clone());

    service.join_team(&invite_id, &user_id).await.unwrap();

    assert!(contacts_enqueuer.batches.lock().unwrap().is_empty());
}

#[tokio::test]
async fn team_contacts_invite_join_does_not_enqueue_when_channel_work_rolls_back() {
    let team_id = uuid::Uuid::from_u128(6009);
    let invite_id = uuid::Uuid::from_u128(6010);
    let owner_id = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let user_id = MacroUserIdStr::parse_from_str("macro|joining@example.com").unwrap();
    let team = Team::new(
        team_id,
        "Contacts Team".to_string(),
        "contacts-team".to_string(),
        owner_id.into_owned(),
        false,
        true,
    );
    let team_repository =
        make_enterprise_join_team_repository(team_id, invite_id, &user_id).with_team(team);
    let contacts_enqueuer = RecordingContactsEnqueuer::default();
    let service = TeamServiceImpl::new(
        team_repository.clone(),
        RecordingChannelService {
            fail_auto_join: true,
            ..Default::default()
        },
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    )
    .with_contacts_enqueuer(contacts_enqueuer.clone());

    let error = service.join_team(&invite_id, &user_id).await.unwrap_err();

    assert!(matches!(error, JoinTeamError::TeamError(_)));
    assert_eq!(*team_repository.rollback_accept_calls.lock().unwrap(), 1);
    assert_eq!(*team_repository.get_team_by_id_calls.lock().unwrap(), 0);
    assert!(contacts_enqueuer.batches.lock().unwrap().is_empty());
}

#[tokio::test]
async fn team_contacts_domain_join_enqueues_distinct_owner_and_member_edges() {
    let team_id = uuid::Uuid::from_u128(6011);
    let owner_id = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let user_id = MacroUserIdStr::parse_from_str("macro|joining@example.com").unwrap();
    let teammate_id = "macro|teammate@example.com";
    let team = Team::new(
        team_id,
        "Contacts Team".to_string(),
        "contacts-team".to_string(),
        owner_id.clone().into_owned(),
        false,
        true,
    );
    let team_repository = make_enterprise_domain_join_team_repository(team_id, &user_id)
        .with_team(team)
        .with_team_members(vec![
            make_team_member(team_id, teammate_id, TeamRole::Member),
            make_team_member(team_id, teammate_id, TeamRole::Admin),
            make_team_member(team_id, user_id.as_ref(), TeamRole::Member),
        ]);
    let contacts_enqueuer = RecordingContactsEnqueuer::default();
    let service = TeamServiceImpl::new(
        team_repository,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    )
    .with_contacts_enqueuer(contacts_enqueuer.clone());

    service
        .try_join_team_by_domain(&user_id)
        .await
        .unwrap()
        .expect("user should join the team");

    let batches = contacts_enqueuer.batches.lock().unwrap();
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0].len(), 2);
    assert_eq!(
        contact_connection_set(&batches[0]),
        HashSet::from([
            (user_id.as_ref().to_string(), owner_id.as_ref().to_string()),
            (user_id.as_ref().to_string(), teammate_id.to_string()),
        ])
    );
}

#[tokio::test]
async fn team_contacts_domain_join_does_not_enqueue_without_matching_team() {
    let user_id = MacroUserIdStr::parse_from_str("macro|joining@example.com").unwrap();
    let team_repository = MockTeamRepository::new(
        Vec::new(),
        "Contacts Team",
        Arc::new(Mutex::new(Vec::new())),
    );
    let contacts_enqueuer = RecordingContactsEnqueuer::default();
    let service = TeamServiceImpl::new(
        team_repository.clone(),
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    )
    .with_contacts_enqueuer(contacts_enqueuer.clone());

    let member = service.try_join_team_by_domain(&user_id).await.unwrap();

    assert!(member.is_none());
    assert_eq!(*team_repository.get_team_by_id_calls.lock().unwrap(), 0);
    assert!(contacts_enqueuer.batches.lock().unwrap().is_empty());
}

#[tokio::test]
async fn team_contacts_domain_join_does_not_enqueue_for_existing_member() {
    let team_id = uuid::Uuid::from_u128(6012);
    let user_id = MacroUserIdStr::parse_from_str("macro|joining@example.com").unwrap();
    let mut team_repository = MockTeamRepository::new(
        Vec::new(),
        "Contacts Team",
        Arc::new(Mutex::new(Vec::new())),
    );
    team_repository.team_id_for_domain = Some(team_id);
    team_repository.add_user_to_team_result = None;
    let contacts_enqueuer = RecordingContactsEnqueuer::default();
    let service = TeamServiceImpl::new(
        team_repository.clone(),
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    )
    .with_contacts_enqueuer(contacts_enqueuer.clone());

    let member = service.try_join_team_by_domain(&user_id).await.unwrap();

    assert!(member.is_none());
    assert_eq!(*team_repository.get_team_by_id_calls.lock().unwrap(), 0);
    assert!(contacts_enqueuer.batches.lock().unwrap().is_empty());
}

#[tokio::test]
async fn team_contacts_domain_join_enqueues_past_former_plan_limit() {
    let team_id = uuid::Uuid::from_u128(6013);
    let user_id = MacroUserIdStr::parse_from_str("macro|joining@example.com").unwrap();
    let mut team_repository = MockTeamRepository::new(
        Vec::new(),
        "Contacts Team",
        Arc::new(Mutex::new(Vec::new())),
    );
    let owner = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    team_repository = team_repository.with_team(Team::new(
        team_id,
        "Contacts Team".to_string(),
        "CONTACTS_TEAM".to_string(),
        owner.clone().into_owned(),
        false,
        true,
    ));
    team_repository.team_id_for_domain = Some(team_id);
    team_repository.team_plan = Some(TeamPlan::Idea);
    team_repository.seat_count = FORMER_IDEA_MEMBER_LIMIT;
    team_repository.add_user_to_team_result = Some(make_team_member(
        team_id,
        user_id.as_ref(),
        TeamRole::Member,
    ));
    let contacts_enqueuer = RecordingContactsEnqueuer::default();
    let service = TeamServiceImpl::new(
        team_repository.clone(),
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    )
    .with_contacts_enqueuer(contacts_enqueuer.clone());

    let member = service.try_join_team_by_domain(&user_id).await.unwrap();

    assert_eq!(member.unwrap().team_id, team_id);
    assert_eq!(*team_repository.add_user_to_team_calls.lock().unwrap(), 1);
    let batches = contacts_enqueuer.batches.lock().unwrap();
    assert_eq!(batches.len(), 1);
    assert_eq!(
        contact_connection_set(&batches[0]),
        HashSet::from([(user_id.as_ref().to_string(), owner.as_ref().to_string())])
    );
}

#[tokio::test]
async fn create_team_without_subscription_skips_convert_and_defaults_auto_join() {
    let user_id = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let mark_sent_calls = Arc::new(Mutex::new(Vec::new()));
    let team_repo = MockTeamRepository::new(Vec::new(), "Free Team", mark_sent_calls);
    let created_auto_join_domains = team_repo.created_auto_join_domains.clone();
    let created_team_id = *team_repo.created_team.id();

    let service = TeamServiceImpl::new(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    );

    let team = service
        .create_team(&user_id, "Free Team", true)
        .await
        .unwrap();

    assert_eq!(*team.id(), created_team_id);
    // example.com is not a generic email domain, so the team is created with it.
    assert_eq!(
        *created_auto_join_domains.lock().unwrap(),
        vec![Some("example.com".to_owned())]
    );
}

#[tokio::test]
async fn create_team_generic_domain_does_not_default_auto_join() {
    let generic_user = format!("macro|owner@{}", "gmail.com");
    let user_id = MacroUserIdStr::parse_from_str(&generic_user).unwrap();
    let mark_sent_calls = Arc::new(Mutex::new(Vec::new()));
    let team_repo = MockTeamRepository::new(Vec::new(), "Personal Team", mark_sent_calls);
    let created_auto_join_domains = team_repo.created_auto_join_domains.clone();

    let service = TeamServiceImpl::new(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    );

    service
        .create_team(&user_id, "Personal Team", true)
        .await
        .unwrap();

    assert_eq!(*created_auto_join_domains.lock().unwrap(), vec![None]);
}

#[tokio::test]
async fn create_team_without_domain_join_leaves_auto_join_off() {
    let user_id = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let mark_sent_calls = Arc::new(Mutex::new(Vec::new()));
    let team_repo = MockTeamRepository::new(Vec::new(), "Closed Team", mark_sent_calls);
    let created_auto_join_domains = team_repo.created_auto_join_domains.clone();
    let auto_join_toggle_calls = team_repo.auto_join_toggle_calls.clone();

    let service = TeamServiceImpl::new(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    );

    service
        .create_team(&user_id, "Closed Team", false)
        .await
        .unwrap();

    assert_eq!(*created_auto_join_domains.lock().unwrap(), vec![None]);
    assert!(auto_join_toggle_calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn invite_join_does_not_create_teammate_dms_inline() {
    let team_id = uuid::Uuid::from_u128(7100);
    let invite_id = uuid::Uuid::from_u128(7101);
    let owner = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let joiner = MacroUserIdStr::parse_from_str("macro|joiner@example.com").unwrap();
    let teammate = MacroUserIdStr::parse_from_str("macro|teammate@example.com").unwrap();
    let team = Team::new(
        team_id,
        "DM Team".to_string(),
        "DM_TEAM".to_string(),
        owner.clone().into_owned(),
        false,
        true,
    );
    let team_repository = make_enterprise_join_team_repository(team_id, invite_id, &joiner)
        .with_team(team)
        .with_team_members(vec![
            make_team_member(team_id, owner.as_ref(), TeamRole::Owner),
            make_team_member(team_id, teammate.as_ref(), TeamRole::Member),
            make_team_member(team_id, teammate.as_ref(), TeamRole::Admin),
            make_team_member(team_id, joiner.as_ref(), TeamRole::Member),
        ]);
    let channels = RecordingChannelService::default();
    let event_broker = RecordingEventBroker::default();
    let service = TeamServiceImpl::new(
        team_repository,
        channels.clone(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    )
    .with_event_broker(event_broker.clone());

    service.join_team(&invite_id, &joiner).await.unwrap();

    assert!(channels.ensure_dms_calls.lock().unwrap().is_empty());
    let events = event_broker.events();
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0].envelope["metadata"]["teammate_ids"],
        serde_json::json!([owner.as_ref(), teammate.as_ref()])
    );
}

#[tokio::test]
async fn domain_join_does_not_create_teammate_dms_inline() {
    let team_id = uuid::Uuid::from_u128(7110);
    let owner = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    let joiner = MacroUserIdStr::parse_from_str("macro|joiner@example.com").unwrap();
    let teammate = MacroUserIdStr::parse_from_str("macro|teammate@example.com").unwrap();
    let team = Team::new(
        team_id,
        "DM Team".to_string(),
        "DM_TEAM".to_string(),
        owner.clone().into_owned(),
        false,
        true,
    );
    let team_repository = make_enterprise_domain_join_team_repository(team_id, &joiner)
        .with_team(team)
        .with_team_members(vec![
            make_team_member(team_id, teammate.as_ref(), TeamRole::Member),
            make_team_member(team_id, teammate.as_ref(), TeamRole::Admin),
            make_team_member(team_id, joiner.as_ref(), TeamRole::Member),
        ]);
    let channels = RecordingChannelService::default();
    let event_broker = RecordingEventBroker::default();
    let service = TeamServiceImpl::new(
        team_repository,
        channels.clone(),
        MockUserRolesAndPermissionsService::default(),
        Arc::new(MockNotificationIngress::new(HashSet::new())),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    )
    .with_event_broker(event_broker.clone());

    service
        .try_join_team_by_domain(&joiner)
        .await
        .unwrap()
        .unwrap();

    assert!(channels.ensure_dms_calls.lock().unwrap().is_empty());
    let events = event_broker.events();
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0].envelope["metadata"]["teammate_ids"],
        serde_json::json!([owner.as_ref(), teammate.as_ref()])
    );
}

// -- Invite reminders --

fn due_reminder(invite: u128, reminder_number: u8) -> DueInviteReminder {
    DueInviteReminder {
        team_invite_id: uuid::Uuid::from_u128(invite),
        team_id: uuid::Uuid::from_u128(8000),
        team_name: "Acme".to_string(),
        email: format!("invitee{invite}@example.com"),
        invited_by: "macro|owner@example.com".to_string(),
        reminder_number,
        enterprise: false,
        paying: true,
        has_subscription: true,
        is_agent: false,
    }
}

fn build_reminder_service(
    due: Vec<DueInviteReminder>,
    fail_indices: HashSet<usize>,
) -> (impl InviteReminderSender, Arc<MockNotificationIngress>) {
    let team_repo = MockTeamRepository::new(Vec::new(), "Acme", Arc::new(Mutex::new(Vec::new())));
    *team_repo.due_invite_reminders.lock().unwrap() = due;
    let notification_ingress = Arc::new(MockNotificationIngress::new(fail_indices));
    let service = TeamServiceImpl::new(
        team_repo,
        RecordingChannelService::default(),
        MockUserRolesAndPermissionsService::default(),
        notification_ingress.clone(),
        NoOpCrmEnqueuer,
        NoOpTeamCrmSettingsRepository,
    );
    (service, notification_ingress)
}

/// Each claimed invite gets one reminder email, marked as a reminder and
/// written by the original inviter, with no in-app notification.
#[tokio::test]
async fn invite_reminders_email_each_claimed_invite() {
    let (service, notification_ingress) =
        build_reminder_service(vec![due_reminder(1, 1), due_reminder(2, 2)], HashSet::new());

    let report = service.send_due_invite_reminders().await.unwrap();

    assert_eq!(
        report,
        InviteReminderReport {
            claimed: 2,
            sent: 2,
            failed: 0
        }
    );
    let requests = notification_ingress.recorded_requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    for (request, invite) in requests.iter().zip([1u128, 2]) {
        let content = &request["req"]["notification"]["content"];
        assert_eq!(content["reminder"], true);
        assert_eq!(content["teamName"], "Acme");
        assert_eq!(content["inviterName"], "Olivia Owner");
        assert_eq!(
            content["teamInviteId"],
            uuid::Uuid::from_u128(invite).to_string()
        );
        assert_eq!(request["req"]["sender_id"], "macro|owner@example.com");
        assert_eq!(
            request["req"]["recipient_ids"],
            serde_json::json!([format!("macro|invitee{invite}@example.com")])
        );
        assert!(!request["build_email"].is_null());
        assert_eq!(request["send_conn_gateway"], false);
    }
}

/// Redelivering the same reminder reuses its notification id, while the
/// next reminder for that invite gets a new one.
#[tokio::test]
async fn invite_reminder_notification_ids_are_stable_per_reminder() {
    let (service, notification_ingress) = build_reminder_service(
        vec![due_reminder(1, 1), due_reminder(1, 1), due_reminder(1, 2)],
        HashSet::new(),
    );

    service.send_due_invite_reminders().await.unwrap();

    let ids: Vec<_> = notification_ingress
        .recorded_requests
        .lock()
        .unwrap()
        .iter()
        .map(|request| request["uuid_to_write"].clone())
        .collect();
    assert_eq!(ids[0], ids[1]);
    assert_ne!(ids[0], ids[2]);
}

/// A failed send is counted and does not stop the rest of the batch.
#[tokio::test]
async fn invite_reminders_keep_going_after_a_failed_send() {
    let (service, notification_ingress) = build_reminder_service(
        vec![due_reminder(1, 1), due_reminder(2, 1), due_reminder(3, 1)],
        HashSet::from([1]),
    );

    let report = service.send_due_invite_reminders().await.unwrap();

    assert_eq!(
        report,
        InviteReminderReport {
            claimed: 3,
            sent: 2,
            failed: 1
        }
    );
    assert_eq!(
        notification_ingress.recorded_requests.lock().unwrap().len(),
        3
    );
}

/// A sweep with nothing due sends nothing.
#[tokio::test]
async fn invite_reminders_with_nothing_due_send_nothing() {
    let (service, notification_ingress) = build_reminder_service(Vec::new(), HashSet::new());

    let report = service.send_due_invite_reminders().await.unwrap();

    assert_eq!(report, InviteReminderReport::default());
    assert!(
        notification_ingress
            .recorded_requests
            .lock()
            .unwrap()
            .is_empty()
    );
}
