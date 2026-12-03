use super::*;
use serde_json::{Value, json};
use std::sync::Arc;

struct TestSecretManager;

impl secretsmanager_client::SecretManager for TestSecretManager {
    type Err = std::io::Error;

    async fn get_secret_value<T: AsRef<str> + Send>(
        &self,
        secret_name: T,
    ) -> Result<Arc<str>, Self::Err> {
        assert_eq!(secret_name.as_ref(), "auth-secret-name");
        Ok(Arc::from("resolved-auth-key"))
    }
}

fn config_values() -> Value {
    json!({
        "ENVIRONMENT": "local",
        "KAFKA_BROKERS": "existing-broker:9092",
        "INTERNAL_API_KEY": "test",
        "AUTHENTICATION_SERVICE_SECRET_KEY": "auth-key"
    })
}

#[test]
fn authentication_key_is_required() {
    let mut values = config_values();
    values
        .as_object_mut()
        .unwrap()
        .remove("AUTHENTICATION_SERVICE_SECRET_KEY");
    let error = serde_json::from_value::<Config>(values).err().unwrap();
    assert!(
        error
            .to_string()
            .contains("AUTHENTICATION_SERVICE_SECRET_KEY")
    );

    let mut values = config_values();
    values["AUTHENTICATION_SERVICE_SECRET_KEY"] = serde_json::Value::Null;
    assert!(serde_json::from_value::<Config>(values).is_err());
}

#[tokio::test]
async fn authentication_key_resolves_remote_secrets() {
    let mut values = config_values();
    values["ENVIRONMENT"] = json!("dev");
    values["AUTHENTICATION_SERVICE_SECRET_KEY"] = json!("auth-secret-name");
    let config: Config = serde_json::from_value(values).unwrap();

    let config = config
        .resolve_remote_secrets(Environment::Develop, &TestSecretManager)
        .await
        .unwrap();
    assert_eq!(
        config.authentication_service_secret_key.as_ref(),
        "resolved-auth-key"
    );
}

#[test]
fn routines_reuse_existing_brokers() {
    let config: Config = serde_json::from_value(config_values()).unwrap();
    assert_eq!(config.kafka_brokers.to_string(), "existing-broker:9092");
}

#[test]
fn the_typesafe_key_is_optional() {
    let config: Config = serde_json::from_value(config_values()).unwrap();
    assert_eq!(config.typesafe_api_key.value(), None);
    let mut values = config_values();
    values["TYPESAFE_API_KEY"] = json!("ts-key");
    let config: Config = serde_json::from_value(values).unwrap();
    assert_eq!(config.typesafe_api_key.value(), Some("ts-key"));
}
