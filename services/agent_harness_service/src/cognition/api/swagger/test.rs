use chat::domain::models::CHAT_MODELS;
use utoipa::OpenApi;

#[test]
fn openapi_publishes_all_chat_models_for_free_tier() {
    let doc = serde_json::to_value(super::ApiDoc::openapi()).unwrap();
    assert_eq!(
        doc["components"]["schemas"]["FreeTierModel"]["enum"],
        serde_json::json!(CHAT_MODELS)
    );
}
