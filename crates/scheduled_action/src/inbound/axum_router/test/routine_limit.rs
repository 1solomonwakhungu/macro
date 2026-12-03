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
