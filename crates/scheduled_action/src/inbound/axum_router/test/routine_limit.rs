use super::*;

#[tokio::test]
async fn activating_past_ten_routines_is_permitted_without_a_plan_gate() {
    let app = router(false);
    for _ in 0..10 {
        let (status, _) = request(&app, "POST", "/scheduled-actions", "owner", cron_action()).await;
        assert_eq!(status, StatusCode::CREATED);
    }

    let (status, _) = request(&app, "POST", "/scheduled-actions", "owner", cron_action()).await;
    assert_eq!(status, StatusCode::CREATED);

    let mut paused = cron_action();
    paused["enabled"] = json!(false);
    let (status, created) = request(&app, "POST", "/scheduled-actions", "owner", paused).await;
    assert_eq!(status, StatusCode::CREATED);
    let url = format!(
        "/scheduled-actions/{}/enabled",
        created["id"].as_str().unwrap()
    );
    let (status, _) = request(&app, "PUT", &url, "owner", json!({"enabled": true})).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn hitting_the_safety_limit_returns_422_with_safety_limit_copy() {
    use crate::domain::routine_limit::RoutineLimit;
    use ai_billing::PlanTier;
    use axum::body::to_bytes;

    let limit = RoutineLimit::for_plan(PlanTier::Free);
    let response = ScheduledActionApiError::Service(anyhow::Error::new(
        ActionPolicyError::RoutineLimitReached(limit),
    ))
    .into_response();
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let body: RoutineLimitErrorBody = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body.limit, limit.max_active());
    assert!(body.error.contains("safety limit"), "{}", body.error);
    assert!(!body.error.contains("plan's limit"), "{}", body.error);
}
