use super::*;

#[test]
fn device_prompt_requires_the_exact_verification_destination() {
    let mut start = json!({"type":"chatgptDeviceCode","loginId":"test",
        "verificationUrl":DEVICE_URL,"userCode":"TEST-ONLY"});
    assert!(device_prompt(&start).is_ok());
    start["verificationUrl"] = json!("https://example.org/codex/device");
    assert!(device_prompt(&start).is_err());
    start["verificationUrl"] = json!(DEVICE_URL);
    start["userCode"] = json!("test\ntext");
    assert!(device_prompt(&start).is_err());
}

#[test]
fn only_visible_distinct_models_can_route_agent_requests() {
    let mut models = vec![];
    append_models(
        &json!({"data":[{"id":"entry","model":"test-1.0"},{"id":"a","hidden":true},
        {"model":"--help"},{"model":"bad model"},{"model":"bad;value"},{"model":"$(value)"}]}),
        &mut models,
    )
    .unwrap();
    append_models(
        &json!({"data":[{"model":"test-1.0"},{"id":"test-2"}]}),
        &mut models,
    )
    .unwrap();
    assert_eq!(models, ["test-1.0", "test-2"]);
    let selected = route("codex/test-2", &models).unwrap();
    assert_eq!(selected.transport, ProviderTransport::Codex);
    assert_eq!(selected.model, "test-2");
    assert_eq!(selected.api_key, None);
    assert!(route("custom/Codex/test-2", &models).is_none());
    assert!(route("codex/test-2", &[]).is_none());
    assert!(route("codex/a", &models).is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn matches_login_completion_and_follows_model_pages() {
    // All replies are synthetic. The test never opens a browser or reads user settings.
    let mut child = Command::new("/bin/sh").arg("-c").arg(r#"
        read -r init
        echo '{"id":1,"result":{}}'
        read -r initialized
        read -r account
        echo '{"id":2,"result":{"account":null}}'
        read -r start
        echo '{"id":3,"result":{"type":"chatgptDeviceCode","loginId":"test","verificationUrl":"https://auth.openai.com/codex/device","userCode":"TEST-ONLY"}}'
        echo '{"method":"account/login/completed","params":{"loginId":"other","success":false}}'
        echo '{"method":"account/login/completed","params":{"loginId":"test","success":true}}'
        read -r first
        echo '{"id":4,"result":{"data":[{"model":"first"}],"nextCursor":"next"}}'
        read -r second
        case "$second" in *next*) echo '{"id":5,"result":{"data":[{"model":"second"}],"nextCursor":null}}';; esac
    "#).stdin(Stdio::piped()).stdout(Stdio::piped()).kill_on_drop(true).spawn().unwrap();
    let mut client = Client {
        input: child.stdin.take().unwrap(),
        output: BufReader::new(child.stdout.take().unwrap()),
        request_id: 0,
        pending_login: None,
    };
    let (tx, rx) = async_channel::bounded(2);
    client.login(tx).await.unwrap();
    assert!(rx.recv().await.unwrap().is_some());
    assert_eq!(rx.recv().await.unwrap(), None);
    assert_eq!(client.list().await.unwrap(), ["first", "second"]);
    assert!(child.wait().await.unwrap().success());
}

#[test]
fn codex_tool_calls_require_an_advertised_warp_function_and_replay_its_result() {
    let tools = openai_tools_for_supported_tools(&[api::ToolType::RunShellCommand]);
    let params = json!({"tool":"warp_run_shell_command","callId":"call_test","arguments":{"command":"pwd","wait_until_completion":false}});
    assert!(dynamic_call(&params, &[]).is_err());
    let call = dynamic_call(&params, &tools).unwrap();
    let message = api_tool_call_message_for_supported_tools(
        "task",
        "request",
        call.clone(),
        &[api::ToolType::RunShellCommand],
        false,
    )
    .unwrap();
    assert!(matches!(
        message.message,
        Some(api::message::Message::ToolCall(_))
    ));
    let input = turn_input(&[
        ChatMessage::system("instructions".into()),
        ChatMessage::user("query".into()),
        ChatMessage::assistant_tool_call(call),
        ChatMessage::tool("call_test".into(), "output".into()),
    ])
    .unwrap();
    assert_eq!(input.history[1]["name"], "warp_run_shell_command");
    assert_eq!(input.history[2]["call_id"], "call_test");
    assert_eq!(input.history[2]["output"], "output");
    assert_eq!(input.instructions, "instructions");
}

#[tokio::test]
#[ignore = "Uses the installed Codex CLI and one synthetic ChatGPT request"]
async fn codex_live_native_agent_stream() {
    let (mut child, mut client) = start().unwrap();
    assert!(client.signed_in().await.unwrap());
    let models = client.list().await.unwrap();
    let _ = child.kill().await;
    let id = format!("codex/{}", models[0]);
    let mut params = crate::ai::agent::api::RequestParams::new_for_test();
    params.model = id.clone().into();
    params.input = vec![AIAgentInput::UserQuery {
        query: "Reply with exactly WARP_OK. Do not call any tools.".to_owned(),
        context: vec![].into(),
        static_query_type: None,
        referenced_attachments: Default::default(),
        user_query_mode: UserQueryMode::Normal,
        running_command: None,
        intended_agent: None,
    }];
    let mut stream = generate(
        route(&id, &models).unwrap(),
        params,
        vec![api::ToolType::RunShellCommand],
    )
    .await
    .unwrap();
    let mut output = String::new();
    let mut selected = false;
    let mut finished = false;
    while let Some(event) = stream.next().await {
        match event.unwrap().r#type {
            Some(api::response_event::Type::ClientActions(actions)) => {
                for action in actions.actions {
                    let messages = match action.action {
                        Some(api::client_action::Action::AddMessagesToTask(add)) => add.messages,
                        Some(api::client_action::Action::AppendToMessageContent(append)) => {
                            append.message.into_iter().collect()
                        }
                        _ => continue,
                    };
                    for message in messages {
                        match message.message {
                            Some(api::message::Message::AgentOutput(delta)) => {
                                output.push_str(&delta.text)
                            }
                            Some(api::message::Message::ModelUsed(model)) => {
                                selected = model.model_id == id
                            }
                            Some(api::message::Message::ToolCall(_)) => {
                                panic!("unexpected tool call")
                            }
                            _ => {}
                        }
                    }
                }
            }
            Some(api::response_event::Type::Finished(_)) => finished = true,
            _ => {}
        }
    }
    assert!(selected && finished && output.trim() == "WARP_OK");
}
