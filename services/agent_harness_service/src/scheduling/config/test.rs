use super::*;
use serde_json::{Value, json};

fn config_values() -> Value {
    json!({
        "ENVIRONMENT": "local",
        "KAFKA_BROKERS": "existing-broker:9092",
        "INTERNAL_API_KEY": "test"
    })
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
