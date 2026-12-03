use super::*;

struct OnPlan(PlanTier);

impl RoutinePlans for OnPlan {
    async fn plan(&self, _owner: &MacroUserIdStr<'static>) -> Result<PlanTier> {
        Ok(self.0)
    }
}

struct PlansUnavailable;

impl RoutinePlans for PlansUnavailable {
    async fn plan(&self, _owner: &MacroUserIdStr<'static>) -> Result<PlanTier> {
        bail!("billing is unavailable")
    }
}

fn paused() -> ActionConfiguration {
    ActionConfiguration {
        enabled: false,
        ..configuration(false)
    }
}

#[tokio::test]
async fn free_owner_can_activate_more_than_ten_routines() {
    let svc = service(false);
    for _ in 0..12 {
        svc.create_action(&user_principal(), configuration(false))
            .await
            .unwrap();
    }
    assert_eq!(stored_actions(&svc).len(), 12);
}

#[tokio::test]
async fn every_plan_tier_allows_creating_beyond_ten_routines() {
    for tier in [
        PlanTier::Free,
        PlanTier::Premium,
        PlanTier::Business,
        PlanTier::Max,
    ] {
        let base = service(false);
        let svc = ScheduledActionServiceImpl::new(
            base.repo.clone(),
            base.executor.clone(),
            base.dispatcher_tx.clone(),
            grants(&base.repo),
        )
        .with_routine_plans(OnPlan(tier));
        for _ in 0..11 {
            svc.create_action(&user_principal(), configuration(false))
                .await
                .unwrap();
        }
        assert_eq!(stored_actions(&base).len(), 11);
    }
}

#[tokio::test]
async fn enabling_and_rescheduling_beyond_ten_routines_succeeds() {
    let svc = service(false);
    let paused_id = svc
        .create_action(&user_principal(), paused())
        .await
        .unwrap()
        .id
        .unwrap();
    let finished_id = svc
        .create_action(&user_principal(), configuration(false))
        .await
        .unwrap()
        .id
        .unwrap();
    svc.repo
        .actions
        .lock()
        .unwrap()
        .iter_mut()
        .find(|action| action.id == Some(finished_id))
        .unwrap()
        .next_run_at = None;
    for _ in 0..10 {
        svc.create_action(&user_principal(), configuration(false))
            .await
            .unwrap();
    }

    assert!(
        svc.set_enabled(edit_receipt(paused_id), true, Requester::Person)
            .await
            .unwrap()
            .enabled
    );

    let rescheduled = ActionConfiguration {
        trigger: serde_json::from_value(
            json!({"type": "cron", "schedule": "0 0 10 * * *", "timezone": "UTC"}),
        )
        .unwrap(),
        ..configuration(false)
    };
    svc.update_action(
        edit_receipt(finished_id),
        update(rescheduled),
        Requester::Person,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn non_activating_writes_do_not_require_plan_lookup() {
    let base = service(false);
    let mut active = Vec::new();
    for _ in 0..12 {
        let created = base
            .create_action(&user_principal(), configuration(false))
            .await
            .unwrap();
        active.push(created.id.unwrap());
    }

    // Writes that add no active routine never query the plan port.
    let unavailable = ScheduledActionServiceImpl::new(
        base.repo.clone(),
        base.executor.clone(),
        base.dispatcher_tx.clone(),
        grants(&base.repo),
    )
    .with_routine_plans(PlansUnavailable);
    let renamed = ActionConfiguration {
        name: "renamed".into(),
        ..configuration(false)
    };
    unavailable
        .update_action(edit_receipt(active[0]), update(renamed), Requester::Person)
        .await
        .unwrap();
    unavailable
        .set_enabled(edit_receipt(active[1]), false, Requester::Person)
        .await
        .unwrap();
    unavailable
        .create_action(&user_principal(), paused())
        .await
        .unwrap();

    // Re-enabling succeeds without a Free-tier cap at 10.
    assert!(
        base.set_enabled(edit_receipt(active[1]), true, Requester::Person)
            .await
            .unwrap()
            .enabled
    );
}
