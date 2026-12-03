//! ACP session configuration advertised by the in-memory agent.

use std::collections::HashSet;

use agent::{ModelSpeed, ReasoningEffort};
use agent_client_protocol::schema::v1::{
    SessionConfigGroupId, SessionConfigOption, SessionConfigOptionCategory,
    SessionConfigSelectGroup, SessionConfigSelectOption, SessionConfigValueId,
};
use agent_runtime_protocol::domain::action::MODEL_CONFIG_ID;

use super::user_providers::UserProviderModel;

fn built_in_select_option(model: &str) -> SessionConfigSelectOption {
    SessionConfigSelectOption::new(
        SessionConfigValueId::new(model.to_owned()),
        super::models::display_name(model),
    )
    .meta(super::models::supports_images(model).map(|supported| {
        serde_json::Map::from_iter([(
            "macro.supportsImages".to_owned(),
            serde_json::Value::Bool(supported),
        )])
    }))
    .description(
        (super::models::supports_images(model) == Some(false))
            .then(|| "Text only — image attachments are not supported".to_owned()),
    )
}

/// Build session configuration from the actual turn engine catalog and state.
#[must_use]
pub fn session_config_options(
    current_model: &str,
    models: &[&str],
    current_effort: ReasoningEffort,
    current_speed: ModelSpeed,
) -> Vec<SessionConfigOption> {
    session_config_options_with_user_models(
        current_model,
        models,
        &[],
        current_effort,
        current_speed,
    )
}

/// Build session configuration from the turn engine catalog plus any models
/// contributed by the owner's enabled custom providers.
///
/// When `user_models` is empty, keeps the existing ungrouped option list.
/// When `user_models` is non-empty, groups built-in models under `"Macro"` and
/// each custom provider's models under its display name.
#[must_use]
pub fn session_config_options_with_user_models(
    current_model: &str,
    models: &[&str],
    user_models: &[UserProviderModel],
    current_effort: ReasoningEffort,
    current_speed: ModelSpeed,
) -> Vec<SessionConfigOption> {
    let built_in_options: Vec<_> = models
        .iter()
        .map(|model| built_in_select_option(model))
        .collect();

    let model_option = if user_models.is_empty() {
        SessionConfigOption::select(
            MODEL_CONFIG_ID,
            "Model",
            SessionConfigValueId::new(current_model.to_owned()),
            built_in_options,
        )
    } else {
        let mut groups = Vec::new();
        let mut seen_ids: HashSet<String> = models.iter().map(|m| (*m).to_owned()).collect();
        if !built_in_options.is_empty() {
            groups.push(SessionConfigSelectGroup::new(
                SessionConfigGroupId::new("macro"),
                "Macro",
                built_in_options,
            ));
        }

        // Preserve provider encounter order so the model picker follows user config order.
        let mut group_order: Vec<(String, String, Vec<SessionConfigSelectOption>)> = Vec::new();
        for model in user_models {
            if !seen_ids.insert(model.id.clone()) {
                continue;
            }
            let option = SessionConfigSelectOption::new(
                SessionConfigValueId::new(model.id.clone()),
                model.display_name.clone(),
            );
            if let Some((_, _, entries)) = group_order
                .iter_mut()
                .find(|(slug, _, _)| slug == &model.provider_slug)
            {
                entries.push(option);
            } else {
                group_order.push((
                    model.provider_slug.clone(),
                    model.provider_name.clone(),
                    vec![option],
                ));
            }
        }
        for (slug, name, entries) in group_order {
            groups.push(SessionConfigSelectGroup::new(
                SessionConfigGroupId::new(slug),
                name,
                entries,
            ));
        }

        SessionConfigOption::select(
            MODEL_CONFIG_ID,
            "Model",
            SessionConfigValueId::new(current_model.to_owned()),
            groups,
        )
    };

    let mut config = vec![model_option.category(SessionConfigOptionCategory::Model)];
    if !ReasoningEffort::supported(current_model).is_empty() {
        config.push(reasoning_effort_config_option(
            current_model,
            current_effort,
        ));
    }
    if let Some(speed) = speed_config_option(current_model, current_speed) {
        config.push(speed);
    }
    config
}

/// ACP option for the processing tier, offered only when the native model has
/// a tier beyond standard. The option id stays `speed` for existing clients.
pub fn speed_config_option(model: &str, current: ModelSpeed) -> Option<SessionConfigOption> {
    let offered = ModelSpeed::offered(model);
    if offered.len() < 2 {
        return None;
    }
    Some(SessionConfigOption::select(
        SPEED_CONFIG_ID,
        "Priority tier",
        SessionConfigValueId::new(current.as_str()),
        offered
            .into_iter()
            .map(|speed| SessionConfigSelectOption::new(speed.as_str(), speed_label(speed)))
            .collect::<Vec<_>>(),
    ))
}

/// ACP id for the processing tier selector.
pub const SPEED_CONFIG_ID: &str = "speed";

/// The tier's name and its usage multiplier against standard pricing.
fn speed_label(speed: ModelSpeed) -> &'static str {
    match speed {
        ModelSpeed::Standard => "Standard",
        ModelSpeed::Priority => "Priority · 2× usage",
        ModelSpeed::Fast => "Fast · 2× usage",
        ModelSpeed::Ultrafast => "Ultrafast · 6× usage",
    }
}

/// ACP id for Macro's portable reasoning-effort selector.
pub const REASONING_EFFORT_CONFIG_ID: &str = "reasoning_effort";

/// Build the effort option at its current value.
#[must_use]
pub fn reasoning_effort_config_option(
    model: &str,
    current: ReasoningEffort,
) -> SessionConfigOption {
    SessionConfigOption::select(
        REASONING_EFFORT_CONFIG_ID,
        "Reasoning effort",
        SessionConfigValueId::new(current.to_string()),
        ReasoningEffort::supported(model)
            .iter()
            .map(|effort| {
                SessionConfigSelectOption::new(
                    SessionConfigValueId::new(effort.to_string()),
                    effort.display_name(),
                )
            })
            .collect::<Vec<_>>(),
    )
    .category(SessionConfigOptionCategory::ThoughtLevel)
}

/// Model discovery uses the same default session configuration as session/new.
#[must_use]
pub fn model_config_options(current: &str, models: &[&str]) -> Vec<SessionConfigOption> {
    model_config_options_with_user_models(current, models, &[])
}

/// Model discovery including models advertised by the caller's enabled custom
/// providers, grouped by provider display name.
#[must_use]
pub fn model_config_options_with_user_models(
    current: &str,
    models: &[&str],
    user_models: &[UserProviderModel],
) -> Vec<SessionConfigOption> {
    session_config_options_with_user_models(
        current,
        models,
        user_models,
        ReasoningEffort::default(),
        ModelSpeed::Standard,
    )
}

#[cfg(test)]
mod test;
