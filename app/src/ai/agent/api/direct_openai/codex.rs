//! A short-lived client of the installed Codex CLI. Only Codex owns credentials.
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use super::*;
use async_channel::{Receiver, Sender};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, ChildStdout, Command};
use tokio::time::timeout;

pub(crate) const DEVICE_URL: &str = "https://auth.openai.com/codex/device";
const INVALID: &str = "Unexpected Codex reply. Update the Codex CLI and try again.";
const LOGIN_FAILED: &str =
    "Sign-in failed. Check device code access in ChatGPT settings and retry.";
const TIMEOUT: &str = "Codex timed out. Try again.";
const RPC_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_LINE: u64 = 2 * 1024 * 1024;
type Result<T> = std::result::Result<T, &'static str>;

pub(crate) fn route(id: &str, models: &[String]) -> Option<CustomProviderRoute> {
    let model = id.strip_prefix("codex/")?;
    if !crate::settings::valid_codex_model(model) || !models.iter().any(|m| m == model) {
        return None;
    }
    Some(CustomProviderRoute {
        transport: ProviderTransport::Codex,
        provider_name: "Codex".into(),
        model: model.to_owned(),
        // Internal identity for compaction. There is no HTTP destination or BYOK key.
        base_url: "codex:stdio".into(),
        api_key: None,
        api_type: CustomApiType::OpenAiResponses,
        prompt_caching: true,
        capabilities: Default::default(),
    })
}

fn executable() -> Result<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs = std::env::split_paths(&path)
        .filter(|p| p.is_absolute())
        .collect::<Vec<_>>();
    dirs.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ]);
    if let Some(home) = dirs::home_dir() {
        dirs.push(home.join(".local/bin"));
    }
    let file = if cfg!(windows) { "codex.exe" } else { "codex" };
    dirs.into_iter()
        .map(|dir| dir.join(file))
        .find(|path| path.is_file())
        .ok_or("Install Codex CLI in a directory on PATH.")
}

struct Client {
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    request_id: u64,
    pending_login: Option<String>,
}

impl Client {
    async fn send(&mut self, message: Value) -> Result<()> {
        self.input
            .write_all(format!("{message}\n").as_bytes())
            .await
            .map_err(|_| INVALID)
    }

    async fn read(&mut self) -> Result<Value> {
        let mut line = Vec::new();
        (&mut self.output)
            .take(MAX_LINE)
            .read_until(b'\n', &mut line)
            .await
            .map_err(|_| INVALID)?;
        if line.last() != Some(&b'\n') {
            return Err(INVALID);
        }
        serde_json::from_slice(&line).map_err(|_| INVALID)
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        self.request_id += 1;
        timeout(RPC_TIMEOUT, async {
            self.send(json!({"id":self.request_id, "method":method, "params":params}))
                .await?;
            loop {
                let mut reply = self.read().await?;
                if reply["id"] == self.request_id && reply.get("method").is_none() {
                    return reply.get_mut("result").map(Value::take).ok_or(INVALID);
                }
            }
        })
        .await
        .map_err(|_| TIMEOUT)?
    }

    async fn signed_in(&mut self) -> Result<bool> {
        self.request("initialize", json!({
            "capabilities":{"experimentalApi":true},
            "clientInfo":{"name":"warp_oss","title":"WarpOss","version":env!("CARGO_PKG_VERSION")}
        })).await?;
        self.send(json!({"method":"initialized"})).await?;
        let status = self
            .request("account/read", json!({"refreshToken":false}))
            .await?;
        match status.get("account") {
            Some(Value::Null) => Ok(false),
            Some(account) if account["type"] == "chatgpt" => Ok(true),
            Some(_) => {
                return Err(
                    "Codex already uses another login. Switch to ChatGPT in the Codex CLI first.",
                );
            }
            None => return Err(INVALID),
        }
    }

    async fn login(&mut self, code: Sender<Option<String>>) -> Result<()> {
        if self.signed_in().await? {
            return Ok(());
        }
        let start = self
            .request("account/login/start", json!({"type":"chatgptDeviceCode"}))
            .await
            .map_err(|_| LOGIN_FAILED)?;
        let (login, user_code) = device_prompt(&start)?;
        self.pending_login = Some(login.to_owned());
        code.send(Some(user_code.to_owned()))
            .await
            .map_err(|_| LOGIN_FAILED)?;
        loop {
            let event = self.read().await?;
            if event["method"] == "account/login/completed" && event["params"]["loginId"] == login {
                self.pending_login = None;
                let _ = code.send(None).await;
                return if event["params"]["success"] == true {
                    Ok(())
                } else {
                    Err(LOGIN_FAILED)
                };
            }
        }
    }

    async fn list(&mut self) -> Result<Vec<String>> {
        let mut cursor = Value::Null;
        let mut models = Vec::new();
        for _ in 0..32 {
            let page = self
                .request(
                    "model/list",
                    json!({"cursor":cursor,"limit":100,"includeHidden":false}),
                )
                .await?;
            append_models(&page, &mut models)?;
            match &page["nextCursor"] {
                Value::Null if models.is_empty() => {
                    return Err("Codex returned no visible models.");
                }
                Value::Null => return Ok(models),
                Value::String(next)
                    if !next.is_empty() && cursor.as_str() != Some(next.as_str()) =>
                {
                    cursor = Value::String(next.clone())
                }
                _ => return Err(INVALID),
            }
        }
        Err(INVALID)
    }
}

fn device_prompt(start: &Value) -> Result<(&str, &str)> {
    let code = start["userCode"].as_str().ok_or(INVALID)?;
    let id = start["loginId"].as_str().ok_or(INVALID)?;
    if start["type"] != "chatgptDeviceCode"
        || start["verificationUrl"] != DEVICE_URL
        || id.is_empty()
        || !(4..=32).contains(&code.len())
        || !code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(INVALID);
    }
    Ok((id, code))
}

fn append_models(page: &Value, models: &mut Vec<String>) -> Result<()> {
    for entry in page["data"].as_array().ok_or(INVALID)? {
        if entry["hidden"] == true {
            continue;
        }
        let Some(id) = entry["model"].as_str().or_else(|| entry["id"].as_str()) else {
            continue;
        };
        if crate::settings::valid_codex_model(id) && !models.iter().any(|m| m == id) {
            models.push(id.to_owned());
        }
    }
    Ok(())
}

fn start() -> Result<(tokio::process::Child, Client)> {
    let executable = executable()?;
    let mut child = Command::new(&executable)
        .args([
            "app-server",
            "--listen",
            "stdio://",
            "-c",
            "model_provider=openai",
            "-c",
            "features.hooks=false",
            "-c",
            "features.apps=false",
            "-c",
            "features.memories=false",
            "-c",
            "features.multi_agent=false",
            "-c",
            "mcp_servers={}",
            "-c",
            "web_search=disabled",
        ])
        .current_dir(dirs::home_dir().ok_or("Cannot find the home directory.")?)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "Cannot start Codex. Check the CLI installation.")?;
    let client = Client {
        input: child.stdin.take().ok_or(INVALID)?,
        output: BufReader::new(child.stdout.take().ok_or(INVALID)?),
        request_id: 0,
        pending_login: None,
    };
    Ok((child, client))
}

pub(crate) async fn connect(
    code: Sender<Option<String>>,
    cancel: Receiver<()>,
) -> Result<Vec<String>> {
    let (mut child, mut client) = start()?;
    let result = tokio::select! {
        _ = cancel.recv() => Err("Sign-in canceled."),
        result = timeout(Duration::from_secs(600), async {
            client.login(code).await?;
            client.list().await
        }) => result.unwrap_or(Err(TIMEOUT)),
    };
    if let Some(id) = client.pending_login.take() {
        let _ = timeout(
            Duration::from_secs(1),
            client.request("account/login/cancel", json!({"loginId":id})),
        )
        .await;
    }
    drop(client);
    let _ = child.kill().await;
    result
}

// Rebuild the model context from Warp's authoritative conversation on each request.
// Never resume an independent Codex conversation after a model switch, edit or undo.
struct TurnInput {
    instructions: String,
    history: Vec<Value>,
    prompt: String,
}

fn turn_input(messages: &[ChatMessage]) -> Result<TurnInput> {
    let mut history = Vec::new();
    let mut instructions = Vec::new();
    let mut prompt = None;
    for (index, message) in messages.iter().enumerate() {
        let text = match &message.content {
            Some(ChatMessageContent::Text(text)) => text.clone(),
            Some(ChatMessageContent::Parts(parts)) => {
                if parts.iter().any(|p| p.kind != "text") {
                    return Err("Codex currently supports text input only.");
                }
                parts
                    .iter()
                    .filter_map(|p| p.text.as_deref())
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            None => String::new(),
        };
        match message.role {
            "system" => instructions.push(text),
            "user" if index + 1 == messages.len() => prompt = Some(text),
            "user" | "assistant" => {
                if !text.is_empty() {
                    let kind = if message.role == "assistant" {
                        "output_text"
                    } else {
                        "input_text"
                    };
                    history.push(json!({"type":"message","role":message.role,
                        "content":[{"type":kind,"text":text}]}));
                }
                for call in &message.tool_calls {
                    history.push(json!({"type":"function_call","call_id":call.id,
                        "name":format!("warp_{}", call.function.name),"arguments":call.function.arguments}));
                }
            }
            "tool" => {
                let id = message
                    .tool_call_id
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .ok_or(INVALID)?;
                history.push(json!({"type":"function_call_output","call_id":id,"output":text}));
            }
            _ => return Err(INVALID),
        }
    }
    Ok(TurnInput {
        instructions: instructions.join("\n\n"),
        history,
        prompt: prompt.unwrap_or_else(|| {
            "Continue the current task using the preceding tool results.".into()
        }),
    })
}

const TOOL_POLICY: &str = "Use only the supplied warp_ functions. Warp executes them in the user's session. Request one function at a time. Do not use built-in Codex tools.";

fn thread_options(body: &ChatCompletionRequest, instructions: &str) -> Value {
    let tools: Vec<_> = body
        .tools
        .iter()
        .map(|tool| {
            json!({
                "type":"function", "name":format!("warp_{}",tool.function.name),
                "description":tool.function.description, "inputSchema":tool.function.parameters,
                "deferLoading":false,
            })
        })
        .collect();
    json!({
        "model":body.model, "modelProvider":"openai", "allowProviderModelFallback":false,
        "ephemeral":true, "environments":[], "sandbox":"read-only", "approvalPolicy":"never",
        "isolatedDynamicTools":true, "baseInstructions":instructions,
        "developerInstructions":TOOL_POLICY, "dynamicTools":tools,
    })
}

enum Output {
    Text(String),
    Call(OpenAIToolCall),
}

fn dynamic_call(params: &Value, tools: &[OpenAITool]) -> Result<OpenAIToolCall> {
    let name = params["tool"]
        .as_str()
        .and_then(|s| s.strip_prefix("warp_"))
        .ok_or(INVALID)?;
    if !tools.iter().any(|tool| tool.function.name == name)
        || !params["arguments"].is_object()
        || !params["namespace"].is_null()
    {
        return Err("Codex requested an unavailable Warp tool.");
    }
    Ok(OpenAIToolCall {
        id: params["callId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or(INVALID)?
            .to_owned(),
        kind: "function".to_owned(),
        function: OpenAIFunctionCall {
            name: name.to_owned(),
            arguments: params["arguments"].to_string(),
        },
    })
}

fn run_turn(body: &ChatCompletionRequest) -> impl futures_util::Stream<Item = Result<Output>> + '_ {
    async_stream::try_stream! {
        let input = turn_input(&body.messages)?;
        let (_child, mut client) = start()?;
        if !client.signed_in().await? {
            Err("Sign in with Codex in LLM providers before using this model.")?;
        }
        let directory = tempfile::tempdir().map_err(|_| "Cannot create a temporary Codex directory.")?;
        let mut options = thread_options(body, &input.instructions);
        options["cwd"] = json!(directory.path());
        let thread = client.request("thread/start", options).await
            .map_err(|_| "Cannot open a Codex thread. Update the CLI or refresh models.")?;
        if thread["model"] != body.model || thread["modelProvider"] != "openai" {
            Err("Codex did not select the requested model. Refresh models in LLM providers.")?;
        }
        let thread_id = thread["thread"]["id"].as_str().ok_or(INVALID)?;
        if !input.history.is_empty() {
            client.request("thread/inject_items", json!({
                "threadId":thread_id, "items":input.history,
            })).await.map_err(|_| "Codex could not load the Warp conversation history.")?;
        }
        let turn = client.request("turn/start", json!({
            "threadId":thread_id, "input":[{"type":"text","text":input.prompt}],
            "environments":[],
        })).await.map_err(|_| "Codex could not start a turn. Check the selected model.")?;
        let turn_id = turn["turn"]["id"].as_str().ok_or(INVALID)?;
        let mut streamed = HashSet::new();
        loop {
            let event = timeout(Duration::from_secs(300),client.read()).await.map_err(|_| TIMEOUT)??;
            let params = &event["params"];
            let method = event["method"].as_str().ok_or(INVALID)?;
            if event.get("id").is_some() && (method != "item/tool/call"
                || params["threadId"] != thread_id || params["turnId"] != turn_id) {
                Err("Codex requested an unsupported operation. Warp did not approve it.")?;
            }
            if params["threadId"] != thread_id { continue; }
            if method == "turn/completed" && params["turn"]["id"] == turn_id {
                if params["turn"]["status"] != "completed" {
                    Err("Codex did not complete the turn. Check the login and model availability.")?;
                }
                break;
            }
            if params["turnId"] != turn_id { continue; }
            match method {
                "item/agentMessage/delta" => {
                    let delta = params["delta"].as_str().ok_or(INVALID)?;
                    if !delta.is_empty() {
                        streamed.insert(params["itemId"].as_str().ok_or(INVALID)?.to_owned());
                        yield Output::Text(delta.to_owned());
                    }
                }
                "item/completed" if params["item"]["type"]=="agentMessage" => {
                    let item = &params["item"];
                    if !streamed.contains(item["id"].as_str().ok_or(INVALID)?) {
                        yield Output::Text(item["text"].as_str().ok_or(INVALID)?.to_owned());
                    }
                }
                "item/tool/call" if event.get("id").is_some() => {
                    // Stop at the first request. The next native Warp turn supplies its result.
                    yield Output::Call(dynamic_call(params,&body.tools)?);
                    break;
                }
                "model/rerouted" => Err("Codex changed the requested model. Refresh Codex models.")?,
                "error" if params["willRetry"] != true => Err("Codex rejected the request. Check the login and model availability.")?,
                _ => {}
            }
        }
    }
}

fn failure(message: &'static str) -> AIApiError {
    AIApiError::Other(anyhow::anyhow!(message))
}

pub(super) async fn complete_text(
    body: &ChatCompletionRequest,
) -> std::result::Result<String, AIApiError> {
    let mut text = String::new();
    let mut output = Box::pin(run_turn(body));
    while let Some(item) = output.next().await {
        match item.map_err(failure)? {
            Output::Text(delta) => text.push_str(&delta),
            Output::Call(_) => return Err(failure(INVALID)),
        }
    }
    if text.trim().is_empty() {
        return Err(failure("Codex returned an empty response."));
    }
    Ok(text)
}

pub(super) fn stream_turn(
    body: ChatCompletionRequest,
    task_id: String,
    request_id: String,
    mut prefix: Vec<api::ClientAction>,
    supported: Vec<api::ToolType>,
    long_running: bool,
) -> ResponseStream {
    Box::pin(stream! {
        let mut state = StreamCompletionState::default();
        let mut output = Box::pin(run_turn(&body));
        let mut calls = 0;
        while let Some(item) = output.next().await {
            match item {
                Ok(Output::Text(delta)) => {
                    for event in state.apply_chunk(protocols::text_chunk(Some(delta)), &task_id, &request_id, &mut prefix) {
                        yield Ok(event);
                    }
                }
                Ok(Output::Call(call)) => {
                    match api_tool_call_message_for_supported_tools(&task_id,&request_id,call,&supported,long_running) {
                        Ok(message) => {
                            calls += 1;
                            prefix.push(add_messages_action(&task_id,vec![message]));
                            yield Ok(client_actions_event(take_prefix_actions(&mut prefix)));
                        }
                        Err(error) => { yield Err(Arc::new(error)); return; }
                    }
                }
                Err(message) => { yield Err(Arc::new(failure(message))); return; }
            }
        }
        if !state.has_content && calls == 0 {
            yield Err(Arc::new(failure("Codex returned an empty response.")));
            return;
        }
        yield Ok(finished_event_for_openai_finish_reason(Some(if calls==0 {"stop"} else {"tool_calls"}),calls));
    })
}

#[cfg(test)]
#[path = "codex_tests.rs"]
mod tests;
