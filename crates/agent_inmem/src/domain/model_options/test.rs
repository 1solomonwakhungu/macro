use super::model_config_options;
use agent_fold::domain::model_selection::model_selection;

#[test]
fn routed_options_use_house_names() {
    let options = model_config_options(
        "fireworks/kimi-k3",
        &["fireworks/kimi-k3", "anthropic/claude-sonnet-5-5"],
    );
    let selection = model_selection(&options).expect("a model select");
    assert_eq!(selection.current, "fireworks/kimi-k3");
    assert_eq!(
        selection
            .options
            .iter()
            .map(|model| (model.id.as_str(), model.name.as_str()))
            .collect::<Vec<_>>(),
        vec![
            ("fireworks/kimi-k3", "Kimi K3"),
            ("anthropic/claude-sonnet-5-5", "anthropic/claude-sonnet-5-5"),
        ]
    );
}

#[test]
fn model_image_capability_survives_acp_projection() {
    let options = model_config_options(
        "fireworks/glm-5p3",
        &[
            "fireworks/glm-5p3",
            "fireworks/kimi-k3",
            "cerebras/gpt-oss-120b",
            "custom/model",
        ],
    );
    let models = model_selection(&options).unwrap().options;
    assert_eq!(
        models
            .iter()
            .map(|model| model.supports_images)
            .collect::<Vec<_>>(),
        vec![Some(false), Some(true), Some(false), None]
    );
    assert!(
        models[0]
            .description
            .as_deref()
            .unwrap()
            .contains("Text only")
    );
}

#[test]
fn speed_is_advertised_only_for_supported_models_with_current_value() {
    use agent::{ModelSpeed, ReasoningEffort};
    use agent_client_protocol::schema::v1::{SessionConfigKind, SessionConfigSelectOptions};
    for (model, speed) in [
        ("openai/gpt-6-astra", ModelSpeed::Ultrafast),
        ("openai/gpt-6.2-sol", ModelSpeed::Ultrafast),
    ] {
        let options =
            super::session_config_options(model, &[model], ReasoningEffort::Default, speed);
        let option = options
            .iter()
            .find(|option| option.id.to_string() == "speed")
            .unwrap();
        let SessionConfigKind::Select(select) = &option.kind else {
            panic!("speed must be selectable")
        };
        assert_eq!(select.current_value.to_string(), speed.as_str());
        let SessionConfigSelectOptions::Ungrouped(choices) = &select.options else {
            panic!("speed choices are flat")
        };
        assert_eq!(
            choices
                .iter()
                .map(|choice| choice.value.to_string())
                .collect::<Vec<_>>(),
            ["standard", "priority", "ultrafast"]
        );
    }
    assert!(super::speed_config_option("anthropic/claude-opus-5-5", ModelSpeed::Fast).is_none());
    assert!(
        super::speed_config_option("anthropic/claude-sonnet-5-5", ModelSpeed::Standard).is_none()
    );
}

#[test]
fn user_provider_models_group_by_provider_display_name() {
    use crate::domain::user_providers::UserProviderModel;

    let user_models = vec![
        UserProviderModel {
            id: "openrouter/deepseek/deepseek-r1".to_owned(),
            display_name: "DeepSeek R1".to_owned(),
            provider_slug: "openrouter".to_owned(),
            provider_name: "OpenRouter".to_owned(),
            is_default: true,
        },
        UserProviderModel {
            id: "openrouter/qwen/qwen-2.5-coder".to_owned(),
            display_name: "qwen/qwen-2.5-coder".to_owned(),
            provider_slug: "openrouter".to_owned(),
            provider_name: "OpenRouter".to_owned(),
            is_default: false,
        },
        UserProviderModel {
            id: "local-ollama/llama3.3".to_owned(),
            display_name: "Llama 3.3".to_owned(),
            provider_slug: "local-ollama".to_owned(),
            provider_name: "Local Ollama".to_owned(),
            is_default: false,
        },
    ];

    let options = super::model_config_options_with_user_models(
        "openrouter/deepseek/deepseek-r1",
        &["anthropic/claude-sonnet-5-5"],
        &user_models,
    );
    let selection = model_selection(&options).expect("grouped model select should project");
    assert_eq!(selection.current, "openrouter/deepseek/deepseek-r1");
    assert_eq!(
        selection
            .options
            .iter()
            .map(|opt| (opt.id.as_str(), opt.name.as_str(), opt.group.as_deref()))
            .collect::<Vec<_>>(),
        vec![
            (
                "anthropic/claude-sonnet-5-5",
                "anthropic/claude-sonnet-5-5",
                Some("Macro"),
            ),
            (
                "openrouter/deepseek/deepseek-r1",
                "DeepSeek R1",
                Some("OpenRouter"),
            ),
            (
                "openrouter/qwen/qwen-2.5-coder",
                "qwen/qwen-2.5-coder",
                Some("OpenRouter"),
            ),
            ("local-ollama/llama3.3", "Llama 3.3", Some("Local Ollama"),),
        ]
    );
}
