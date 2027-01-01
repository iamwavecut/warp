use super::*;
use crate::LaunchMode;
use crate::ai::execution_profiles::profiles::AIExecutionProfilesModel;
use crate::ai::mcp::TemplatableMCPServerManager;
use crate::settings::{AISettings, CustomProviderCapabilities, CustomProviderConfig};
use crate::test_util::settings::initialize_settings_for_tests;
use crate::workspaces::user_workspaces::UserWorkspaces;
use settings::Setting;
use warpui::{App, SingletonEntity};

#[test]
fn startup_loads_existing_custom_provider_models() {
    App::test((), |mut app| async move {
        initialize_settings_for_tests(&mut app);
        app.add_singleton_model(UserWorkspaces::default_mock);
        app.add_singleton_model(|_| TemplatableMCPServerManager::default());
        app.add_singleton_model(|ctx| {
            AIExecutionProfilesModel::new(&LaunchMode::new_for_unit_test(), ctx)
        });
        AISettings::handle(&app).update(&mut app, |settings, ctx| {
            settings
                .custom_providers
                .set_value(
                    vec![
                        CustomProviderConfig {
                            local_id: None,
                            name: "local-keyless".to_string(),
                            base_url: "http://localhost:1234/v1".to_string(),
                            models: vec!["p0-keyless".to_string()],
                            api_key_env_var: None,
                            api_type: Default::default(),
                            capabilities: Default::default(),
                            ..Default::default()
                        },
                        CustomProviderConfig {
                            local_id: None,
                            name: "local-keyed".to_string(),
                            base_url: "http://localhost:5678/v1".to_string(),
                            models: vec!["p0-keyed".to_string()],
                            api_key_env_var: Some("P0_LOCAL_API_KEY".to_string()),
                            api_type: Default::default(),
                            capabilities: Default::default(),
                            ..Default::default()
                        },
                    ],
                    ctx,
                )
                .unwrap();
        });

        let preferences = app.add_singleton_model(LLMPreferences::new);

        assert_eq!(
            preferences.read(&app, |preferences, _| {
                preferences
                    .get_base_llm_choices_for_agent_mode()
                    .map(|model| model.id.to_string())
                    .collect::<Vec<_>>()
            }),
            vec![
                "custom/local-keyless/p0-keyless",
                "custom/local-keyed/p0-keyed"
            ],
            "custom providers configured before startup should populate the Agent Mode catalog"
        );
    });
}

#[test]
fn startup_catalog_skips_ambiguous_custom_provider_names() {
    App::test((), |mut app| async move {
        initialize_settings_for_tests(&mut app);
        app.add_singleton_model(UserWorkspaces::default_mock);
        app.add_singleton_model(|_| TemplatableMCPServerManager::default());
        app.add_singleton_model(|ctx| {
            AIExecutionProfilesModel::new(&LaunchMode::new_for_unit_test(), ctx)
        });
        AISettings::handle(&app).update(&mut app, |settings, ctx| {
            settings
                .custom_providers
                .set_value(
                    vec![
                        CustomProviderConfig {
                            name: "ambiguous".to_string(),
                            base_url: "http://localhost:1234/v1".to_string(),
                            models: vec!["first".to_string()],
                            ..Default::default()
                        },
                        CustomProviderConfig {
                            name: "ambiguous".to_string(),
                            base_url: "http://localhost:5678/v1".to_string(),
                            models: vec!["second".to_string()],
                            ..Default::default()
                        },
                        CustomProviderConfig {
                            name: "usable".to_string(),
                            base_url: "http://localhost:9012/v1".to_string(),
                            models: vec!["model".to_string()],
                            ..Default::default()
                        },
                    ],
                    ctx,
                )
                .unwrap();
        });

        let preferences = app.add_singleton_model(LLMPreferences::new);

        assert_eq!(
            preferences.read(&app, |preferences, _| {
                preferences
                    .get_base_llm_choices_for_agent_mode()
                    .map(|model| model.id.to_string())
                    .collect::<Vec<_>>()
            }),
            vec!["custom/usable/model"],
            "ambiguous providers must not be advertised in the local catalog"
        );
    });
}

#[test]
fn startup_without_custom_providers_ignores_stale_cached_models() {
    App::test((), |mut app| async move {
        initialize_settings_for_tests(&mut app);
        app.add_singleton_model(UserWorkspaces::default_mock);
        app.update(|ctx| {
            let stale = LLMInfo {
                display_name: "stale / hosted-model".to_string(),
                base_model_name: "hosted-model".to_string(),
                id: "custom/stale/hosted-model".into(),
                reasoning_level: None,
                usage_metadata: LLMUsageMetadata {
                    request_multiplier: 1,
                    credit_multiplier: None,
                },
                description: None,
                disable_reason: None,
                vision_supported: false,
                spec: None,
                provider: LLMProvider::Custom("stale".to_string()),
                host_configs: HashMap::new(),
                context_window: LLMContextWindow::default(),
                capabilities: None,
            };
            let stale_models = AvailableLLMs::new(stale.id.clone(), [stale], None)
                .expect("stale test model should create an available catalog");
            let cached = ModelsByFeature {
                agent_mode: stale_models.clone(),
                coding: stale_models.clone(),
                cli_agent: Some(stale_models),
                computer_use: Some(default_computer_use_llms()),
            };
            ctx.private_user_preferences()
                .write_value(
                    MODELS_BY_FEATURE_CACHE_KEY,
                    serde_json::to_string(&cached).expect("stale model cache should serialize"),
                )
                .expect("stale model cache should persist");
        });

        let preferences = app.add_singleton_model(LLMPreferences::new);

        assert_eq!(
            preferences.read(&app, |preferences, _| {
                preferences
                    .get_base_llm_choices_for_agent_mode()
                    .map(|model| model.id.to_string())
                    .collect::<Vec<_>>()
            }),
            vec!["auto"],
            "without configured providers, startup should use the explicit local fallback catalog"
        );
    });
}

#[test]
fn custom_model_metadata_reports_effective_capabilities_and_context_window() {
    App::test((), |mut app| async move {
        initialize_settings_for_tests(&mut app);
        app.add_singleton_model(UserWorkspaces::default_mock);
        app.add_singleton_model(|_| TemplatableMCPServerManager::default());
        app.add_singleton_model(|ctx| {
            AIExecutionProfilesModel::new(&LaunchMode::new_for_unit_test(), ctx)
        });
        AISettings::handle(&app).update(&mut app, |settings, ctx| {
            settings
                .custom_providers
                .set_value(
                    vec![CustomProviderConfig {
                        local_id: None,
                        name: "local-capabilities".to_string(),
                        base_url: "http://localhost:1234/v1".to_string(),
                        models: vec!["model".to_string()],
                        api_key_env_var: None,
                        api_type: Default::default(),
                        capabilities: CustomProviderCapabilities {
                            chat: true,
                            tools: false,
                            vision: true,
                            embeddings: true,
                            embedding_model: Some("local-embedding".to_string()),
                            transcription: true,
                            transcription_model: Some("local-whisper".to_string()),
                            context_window_tokens: Some(32_000),
                            max_output_tokens: None,
                            reasoning_effort: None,
                        },
                        ..Default::default()
                    }],
                    ctx,
                )
                .unwrap();
        });

        let preferences = app.add_singleton_model(LLMPreferences::new);
        let model = preferences.read(&app, |preferences, _app| {
            preferences
                .get_base_llm_choices_for_agent_mode()
                .find(|model| model.id.as_str() == "custom/local-capabilities/model")
                .cloned()
                .expect("configured custom model should be in the local catalog")
        });

        assert_eq!(
            model.capabilities,
            Some(LLMCapabilities {
                chat: true,
                tools: false,
                vision: true,
                embeddings: true,
                transcription: true,
            })
        );
        assert!(model.vision_supported);
        assert_eq!(model.context_window.max, 32_000);
        assert_eq!(model.context_window.default_max, 32_000);
        assert!(!model.context_window.is_configurable);
    });
}

// -- DisableReason::should_clear_preference tests --

#[test]
fn should_clear_preference_admin_disabled() {
    // AdminDisabled always clears, regardless of BYOK status.
    assert!(DisableReason::AdminDisabled.should_clear_preference());
}

#[test]
fn should_clear_preference_unavailable() {
    assert!(DisableReason::Unavailable.should_clear_preference());
}

#[test]
fn should_not_clear_preference_out_of_requests() {
    // Transient — never clears.
    assert!(!DisableReason::OutOfRequests.should_clear_preference());
}

#[test]
fn should_not_clear_preference_provider_outage() {
    // Transient — never clears.
    assert!(!DisableReason::ProviderOutage.should_clear_preference());
}

#[test]
fn llm_info_deserializes_without_base_model_name() {
    let raw = r#"{
            "display_name": "gpt-4o",
            "id": "gpt-4o",
            "usage_metadata": {
                "request_multiplier": 1,
                "credit_multiplier": null
            },
            "description": null,
            "disable_reason": null,
            "vision_supported": false,
            "spec": null,
            "provider": "Unknown"
        }"#;

    let info: LLMInfo = serde_json::from_str(raw).expect("should deserialize");
    assert_eq!(info.display_name, "gpt-4o");
    assert_eq!(info.base_model_name, "gpt-4o");
    assert_eq!(info.capabilities, None);
}

#[test]
fn llm_info_deserializes_host_configs_as_vec() {
    // Wire format from server: host_configs is a Vec
    let raw = r#"{
            "display_name": "gpt-4o",
            "id": "gpt-4o",
            "usage_metadata": { "request_multiplier": 1, "credit_multiplier": null },
            "provider": "OpenAI",
            "host_configs": [
                { "enabled": true, "model_routing_host": "DirectApi" },
                { "enabled": false, "model_routing_host": "AwsBedrock" }
            ]
        }"#;

    let info: LLMInfo = serde_json::from_str(raw).expect("should deserialize vec format");
    assert_eq!(info.display_name, "gpt-4o");
    assert_eq!(info.host_configs.len(), 2);
    assert!(
        info.host_configs
            .get(&LLMModelHost::DirectApi)
            .unwrap()
            .enabled
    );
    assert!(
        !info
            .host_configs
            .get(&LLMModelHost::AwsBedrock)
            .unwrap()
            .enabled
    );
}

#[test]
fn llm_info_round_trip_serializes_and_deserializes() {
    // Start with wire format (Vec)
    let wire_json = r#"{
            "display_name": "claude-3",
            "base_model_name": "claude-3",
            "id": "claude-3",
            "usage_metadata": { "request_multiplier": 2, "credit_multiplier": 1.5 },
            "description": "A powerful model",
            "vision_supported": true,
            "provider": "Anthropic",
            "host_configs": [
                { "enabled": true, "model_routing_host": "DirectApi" }
            ]
        }"#;

    // Deserialize from wire format
    let info: LLMInfo = serde_json::from_str(wire_json).expect("should deserialize");

    // Serialize (produces HashMap format)
    let serialized = serde_json::to_string(&info).expect("should serialize");

    // Deserialize again (from HashMap format)
    let round_tripped: LLMInfo =
        serde_json::from_str(&serialized).expect("should deserialize after round trip");

    assert_eq!(info, round_tripped);
}

#[test]
fn custom_provider_legacy_alias_uses_provider_name_without_changing_ids() {
    use settings_value::SettingsValue;

    App::test((), |mut app| async move {
        initialize_settings_for_tests(&mut app);
        let config = CustomProviderConfig::from_file_value(&serde_json::json!({
            "local_id": "connection-id",
            "name": "stable-id",
            "alias": "Work models",
            "base_url": "http://localhost:1234/v1",
            "models": ["model"],
            "api_type": "anthropic_messages",
            "api_key_env_var": "LOCAL_MODEL_KEY",
            "prompt_caching": false
        }))
        .unwrap();
        assert_eq!(config.local_id.as_deref(), Some("connection-id"));
        assert_eq!(config.api_key_env_var.as_deref(), Some("LOCAL_MODEL_KEY"));
        assert!(!config.prompt_caching);
        assert_eq!(
            config.api_type,
            crate::settings::CustomApiType::AnthropicMessages
        );
        assert!(config.to_file_value().get("alias").is_none());
        AISettings::handle(&app).update(&mut app, |settings, ctx| {
            settings
                .custom_providers
                .set_value(vec![config], ctx)
                .unwrap();
        });
        let catalog = app.read(models_by_feature_from_custom_providers);
        let models = &catalog.agent_mode.choices;
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].display_name, "stable-id / model");
        assert_eq!(models[0].id.as_str(), "custom/stable-id/model");
        assert_eq!(
            models[0].provider,
            LLMProvider::Custom("stable-id".to_string())
        );
    });
}

#[test]
fn codex_sign_in_refreshes_the_native_agent_picker_and_preserves_byok() {
    App::test((), |mut app| async move {
        initialize_settings_for_tests(&mut app);
        app.add_singleton_model(UserWorkspaces::default_mock);
        app.add_singleton_model(|_| TemplatableMCPServerManager::default());
        app.add_singleton_model(|ctx| {
            AIExecutionProfilesModel::new(&LaunchMode::new_for_unit_test(), ctx)
        });
        let prefs = app.add_singleton_model(LLMPreferences::new);
        AISettings::handle(&app).update(&mut app, |settings, ctx| {
            assert!(!settings.has_configured_local_model());
            settings
                .codex_models
                .set_value(vec!["alpha".into(), "alpha".into(), "beta".into()], ctx)
                .unwrap();
            assert!(settings.has_configured_local_model());
        });
        prefs.update(&mut app, |p, ctx| {
            p.refresh_available_models(ctx);
            let labels = p
                .get_base_llm_choices_for_agent_mode()
                .map(LLMInfo::menu_display_name)
                .collect::<Vec<_>>();
            assert_eq!(labels, ["Codex / alpha", "Codex / beta"]);
            assert_eq!(p.get_default_base_model(ctx).id.as_str(), "codex/alpha");
        });
        AISettings::handle(&app).update(&mut app, |settings, ctx| {
            settings
                .custom_providers
                .set_value(
                    vec![CustomProviderConfig {
                        name: "Codex".into(),
                        base_url: "http://localhost:9000/v1".into(),
                        models: vec!["local".into()],
                        ..Default::default()
                    }],
                    ctx,
                )
                .unwrap();
        });
        let startup = prefs.read(&app, |_, ctx| models_by_feature_from_custom_providers(ctx));
        assert!(
            startup
                .agent_mode
                .info_for_id(&"codex/beta".into())
                .is_some()
        );
        assert_eq!(startup.agent_mode.default_id.as_str(), "custom/Codex/local");
        AISettings::handle(&app).update(&mut app, |settings, ctx| {
            settings.codex_models.set_value(vec![], ctx).unwrap();
        });
        prefs.update(&mut app, |p, ctx| {
            p.refresh_available_models(ctx);
            let ids = p
                .get_base_llm_choices_for_agent_mode()
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>();
            assert_eq!(ids, ["custom/Codex/local"]);
        });
    });
}
