use serde_json::json;

#[test]
fn antigravity_session_appends_system_prompt_without_claude_options() {
    let meta = super::SessionRequestMeta::antigravity("rules");
    assert_eq!(
        serde_json::to_value(meta).unwrap(),
        serde_json::json!({"antigravity":{"systemPrompt":{"append":"rules"}}})
    );
}

use super::*;

#[test]
fn claude_effort_uses_only_advertised_thought_levels() {
    let session: NewSessionResponse = serde_json::from_value(json!({
        "sessionId":"local", "configOptions":[
            {"id":"model","category":"model","type":"select","options":[{"value":"high"}]},
            {"id":"effort","category":"thought_level","type":"select",
            "options":[{"group":"levels","options":[{"value":"medium"}]}]}
        ]
    }))
    .unwrap();
    assert_eq!(session.effort_option("medium"), Some("effort"));
    assert_eq!(session.effort_option("high"), None);
}

#[test]
fn claude_session_open_requests_use_unsnapshotted_prompt_only_if_supported() {
    for (caps, expected) in [
        (json!({}), None),
        (
            json!({"sessionCapabilities": {"systemPrompt": {}}}),
            Some(json!({"systemPrompt": {"append": "local instructions", "snapshot": false}})),
        ),
    ] {
        let caps: AgentCapabilities = serde_json::from_value(caps).unwrap();
        let params = NewSessionParams {
            cwd: ".".to_owned(),
            mcp_servers: vec![],
            meta: caps.claude_system_prompt(Some("local instructions")),
        };
        let json = serde_json::to_value(params).unwrap();
        assert_eq!(json.get("_meta"), expected.as_ref());
        assert!(json.get("systemPrompt").is_none());
    }
}

#[test]
fn parses_pi_acp_initialize_response() {
    let response: InitializeResponse = serde_json::from_value(json!({
        "protocolVersion": 1,
        "agentInfo": { "name": "pi-acp", "title": "Pi", "version": "0.0.34" },
        "agentCapabilities": {
            "loadSession": true,
            "promptCapabilities": { "image": true, "audio": false, "embeddedContext": false },
            "mcpCapabilities": { "http": true, "sse": false },
        },
        "authMethods": [],
    }))
    .unwrap();

    assert_eq!(response.protocol_version, 1);
    assert_eq!(response.agent_info.unwrap().name, "pi-acp");
    let capabilities = response.agent_capabilities;
    assert!(capabilities.load_session);
    assert_eq!(
        capabilities.prompt_capabilities,
        PromptCapabilities {
            image: true,
            audio: false,
            embedded_context: false,
        }
    );
    assert_eq!(capabilities.extra["mcpCapabilities"]["http"], true);
}

#[test]
fn missing_capabilities_default_to_a_baseline_agent() {
    let response: InitializeResponse =
        serde_json::from_value(json!({ "protocolVersion": 1 })).unwrap();
    assert!(!response.agent_capabilities.load_session);
    assert_eq!(
        response.agent_capabilities.prompt_capabilities,
        PromptCapabilities::default()
    );
    assert!(response.agent_capabilities.extra.is_empty());

    let partial: InitializeResponse = serde_json::from_value(json!({
        "protocolVersion": 1,
        "agentCapabilities": { "promptCapabilities": { "image": true } },
    }))
    .unwrap();
    assert!(partial.agent_capabilities.prompt_capabilities.image);
    assert!(
        !partial
            .agent_capabilities
            .prompt_capabilities
            .embedded_context
    );
}

#[test]
fn session_updates_retain_the_originating_session() {
    let params: SessionUpdateParams = serde_json::from_value(json!({
        "sessionId": "local-session", "update": { "sessionUpdate": "user_message_chunk" }
    }))
    .unwrap();
    assert_eq!(params.session_id.as_deref(), Some("local-session"));
}

#[test]
fn embedded_resource_round_trips_in_wire_shape() {
    let block: ContentBlock = serde_json::from_value(json!({
        "type": "resource",
        "resource": { "uri": "file:///tmp/a.txt", "mimeType": "text/plain", "text": "hi" },
    }))
    .unwrap();
    assert_eq!(block.as_text(), "hi");
    let ContentBlock::Resource { resource } = &block else {
        panic!("expected a resource block");
    };
    assert_eq!(resource.uri, "file:///tmp/a.txt");
    assert_eq!(
        serde_json::to_value(&block).unwrap()["resource"]["mimeType"],
        "text/plain"
    );

    let blob: ContentBlock = serde_json::from_value(json!({
        "type": "resource",
        "resource": { "uri": "file:///tmp/a.bin", "blob": "AAEC" },
    }))
    .unwrap();
    assert_eq!(blob.as_text(), "file:///tmp/a.bin");
}
