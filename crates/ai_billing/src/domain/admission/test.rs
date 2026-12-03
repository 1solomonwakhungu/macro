use super::*;

#[tokio::test]
async fn disabled_admission_always_allows() {
    let user = MacroUserIdStr::try_from("macro|user@example.com").unwrap();
    let result = DisabledAiAdmissionService
        .admit(&user, AiFeature::Chat)
        .await;
    assert_eq!(result, Ok(()));
}
