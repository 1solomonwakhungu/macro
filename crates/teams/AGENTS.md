# teams

## What it is

Part of account/workspace management — team membership, invites, roles,
CRM/analytics settings, and the `macro.teams` lifecycle event producer that
other features subscribe to. See `README.md` for the full event contract
(schema, sanitization, delivery semantics).

## Start here

- `src/domain/team_service.rs`: the main service — creation, invites,
  membership, role changes, auto-join-domain toggle. Team-wide settings
  (default link share, interface language) are fields on `PatchTeamRequest`.
- `src/domain/team_service/admission.rs`: member admission — grants team
  roles and joins team channels, rolling back on failure.
- `src/domain/team_service/invite_link.rs`: the team's shareable invite link
  (`TeamInviteLinkService`) — who may see, create, reset, or turn it off, and
  joining through it via the same direct-join path as domain auto-join.
- `src/domain/domain_notice.rs` + `join_announcement.rs`: the one-time email a
  new work-domain team sends to the creator's same-domain contacts who are not
  on Macro yet (`POST /team/domain-notice`, at most 25 per team). Its
  unsubscribe link is signed by the notification service at send time.
- `src/domain/team_service/invite_reminders.rs` +
  `src/inbound/invite_reminder_worker.rs`: reminder emails for unanswered
  invites, swept hourly in `authentication_service`. The repository claims
  due invites and counts the reminder before sending, so replicas never
  double-send and a failed send drops that reminder rather than retrying.
- `src/domain/invite_rewards.rs`: the `InviteRewarder` port, called when an
  invite is accepted or someone joins through an invite link (rewarding the
  sender or `team_invite_link.created_by`).
- `src/domain/owned_entity_cleanup.rs`: team deletion cleanup. Team deletion
  calls `OwnedEntityCleanup::release_computers` after purging owned entities
  so computers leave through their own lifecycle.
- `src/inbound/axum_router.rs` / `src/inbound/toolset.rs`: HTTP routes and AI
  tool surface.
- `src/domain/contacts_enqueuer.rs` (`ContactsEnqueuer`, adapter
  `outbound/contacts_enqueuer.rs`): the contacts side effects of membership,
  best-effort after the change commits. A join also enqueues legacy edges
  joiner ↔ teammates. Joins and removals send `directory_changed` both ways
  (the roster re-reads the member; the member re-reads the roster), and team
  deletion sends every member the whole roster. Teammates are computed from the
  roster, so nothing is written; a roster over 500 is sent as unknown.
  `authentication_service` wires it through the `contacts-list-writes` gate.
- `src/outbound/team_repo.rs`: the Postgres repository; reads use the supplied pool.
- `src/domain/team_repo.rs`: reuse `get_user_teams` for viewer teams, `get_team_role` for one user's current role, and `get_all_team_members` for rosters, including owners; never trace user IDs in role lookups.

## Scope

- Owns: the `"Team"` table's lifecycle, membership, invites, and the
  `macro.teams` Kafka producer.
- Not here: CRM company/contact sync → `crates/crm` (this crate only enqueues).

## Boundaries

- Depends on: `entity_access`, `contacts` (feature `outbound`), `channels` (feature `backfill_binary`),
  `analytics_client`, `ai_toolset` (feature `ai_tools`).
- Used by: `services/authentication_service`, `services/document_storage_service`,
  `services/calendar_service`, `services/agent_harness_service`,
  `crates/scheduled_action`, `crates/ai_tools`, `crates/calendar_scheduling`.

## Recipes

- Add a team mutation: `src/domain/team_service.rs` → `src/domain/events.rs`
  (new event variant, if it should publish) → `src/outbound/team_repo.rs` →
  `src/inbound/axum_router.rs`.
- Repair missed teammate DMs: `just crates/teams/backfill_teammate_dms_local`
  (see README's "Delivery semantics" for when this is needed).

## Gotchas

- Inviting, creating an invite link, patching the team (roles, CRM access, default share scope), and the auto-join-domain and non-admin-invite toggles refuse an agent's program or a bot (`refuse_programs` in `inbound/axum_router.rs`, `macro_authorization::is_program_run`, 403). A person does those in Settings, Team; an agent account's own key counts as a person.
- A user is on at most one team, enforced only by the `team_owner_id_unique`
  and `team_user_user_id_unique` constraints. `create_team` maps either
  violation to `CreateTeamError::AlreadyOnTeam` (409); a new insert path into
  `team` or `team_user` must map them too, or it answers 500.
- Team routes resolve the caller's current team from the principal. A client
  holding a team (the SDK's `Team` handle) passes it as `team_id` to
  `POST /team/invite` and `GET /team/invites`, and `is_expected_team` answers
  409 in that same request when it is no longer the caller's team; without
  `team_id` the routes act on whatever team is current.
- Invite and reminder emails carry the inviter's display name
  (`TeamRepository::get_user_display_name`). A failed lookup is logged and the
  email falls back to the inviter's address, so it never blocks an invite.
- `team_invite.is_agent` makes an address with no account sign up as an agent.
  `authentication_service`'s agent setup joins the team without a separate
  acceptance. Existing accounts accept like any other invite. Its email links
  to the agent signup page (`/app/signup/agent?team_invite=<id>`).

## Checks

- `cargo test -p teams` (`SQLX_OFFLINE` unset).
- After query changes: `nix develop --command just prepare_db` from the repo root
  inside Nix.

- Registered external chats are human-owned; owned-entity cleanup treats their dependency order like other conversations.

## Related

- Docs: `crates/teams/README.md` · Rules: `.agents/rules/rust/db.md`

## Team vault cleanup

- Run `OwnedEntityCleanup::prepare_team_deletion` before census and ordinary cleanup;
  namespace failures stop before entity, session, or team deletion.
  Retain its optional opaque guard in `ClearedTeam` through row deletion.
  `delete_team` takes the team-share guard, then locks the team row (its `DELETE`) before the cascade reaches members, CRM pipelines and import receipts, all under a five-second `lock_timeout`, and the delete statement (with its cascade) under a 30-second `statement_timeout`, since a stream of import writes can keep it waiting one lock at a time: a timeout of either, or a deadlock, is `TeamError::Busy` (503), and deleting again resumes, since every step before it is idempotent. CRM import writes hold the team row `FOR KEY SHARE` (`crates/crm/AGENTS.md`), so the delete waits for them instead of deadlocking. A new team-scoped CRM writer locks the team row before any row the cascade deletes, unless it holds the team-share guard, which serializes it with deletion already.
- Keep membership removal and rollback unchanged: vault items belong to the team,
  retain their creator, and lose departing members through current membership checks.
- `PATCH /team` accepts `member_crm_access` for a current admin/owner to change a plain member. Lock actor and target memberships before checking current roles; never deny admins/owners or combine this operation with role changes. `GET /team` returns effective `crm_member_access` separately from contribution consent. Removal compensation restores the stored CRM preference captured by `DELETE ... RETURNING`, including denials masked by an admin role.
- CRM preference writes require `CrmAccessRollout`; unwired services refuse them.
  The flag never affects read enforcement or removal compensation. Enable changes
  only after every old membership writer has drained.
