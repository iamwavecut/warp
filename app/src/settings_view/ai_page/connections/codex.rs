//! A short-lived client of the installed Codex CLI. Only Codex owns credentials.
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use async_channel::{Receiver, Sender};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, ChildStdout, Command};
use tokio::time::timeout;

pub(super) const DEVICE_URL: &str = "https://auth.openai.com/codex/device";
const INVALID: &str = "Unexpected Codex reply. Update the Codex CLI and try again.";
const LOGIN_FAILED: &str =
    "Sign-in failed. Check device code access in ChatGPT settings and retry.";
const TIMEOUT: &str = "Codex timed out. Try again.";
const RPC_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_LINE: u64 = 2 * 1024 * 1024;
type Result<T> = std::result::Result<T, &'static str>;

pub(super) struct Catalog {
    executable: String,
    pub models: Vec<String>,
}

impl Catalog {
    pub fn command(&self, index: usize) -> Option<String> {
        let model = self.models.get(index)?;
        Some(format!(
            "{} -c model_provider=openai --model {model}",
            self.executable
        ))
    }
}

fn executable() -> Result<String> {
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
    // This same path will appear verbatim in a terminal command. Do not rely on
    // shell-specific quoting or resolve a second binary in the selected project.
    dirs.into_iter()
        .map(|dir| dir.join(file))
        .filter(|path| path.is_file())
        .filter_map(|path| path.into_os_string().into_string().ok())
        .find(|path| {
            path.bytes().all(|b| {
                b.is_ascii_alphanumeric()
                    || b"/._-".contains(&b)
                    || (cfg!(windows) && b":\\".contains(&b))
            })
        })
        .ok_or("Install Codex CLI in a directory on PATH without spaces or shell characters.")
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

    async fn login(&mut self, code: Sender<Option<String>>) -> Result<()> {
        self.request("initialize", json!({
            "clientInfo":{"name":"warp_oss","title":"WarpOss","version":env!("CARGO_PKG_VERSION")}
        })).await?;
        self.send(json!({"method":"initialized"})).await?;
        let status = self
            .request("account/read", json!({"refreshToken":false}))
            .await?;
        match status.get("account") {
            Some(Value::Null) => {}
            Some(account) if account["type"] == "chatgpt" => return Ok(()),
            Some(_) => {
                return Err(
                    "Codex already uses another login. Switch to ChatGPT in the Codex CLI first.",
                );
            }
            None => return Err(INVALID),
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
        if id.len() <= 128
            && id.starts_with(|c: char| c.is_ascii_alphanumeric())
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            && !models.iter().any(|m| m == id)
        {
            models.push(id.to_owned());
        }
    }
    Ok(())
}

pub(super) async fn connect(code: Sender<Option<String>>, cancel: Receiver<()>) -> Result<Catalog> {
    let executable = executable()?;
    let mut child = Command::new(&executable)
        .args([
            "app-server",
            "--listen",
            "stdio://",
            "-c",
            "model_provider=openai",
        ])
        .current_dir(dirs::home_dir().ok_or("Cannot find the home directory.")?)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "Cannot start Codex. Check the CLI installation.")?;
    let mut client = Client {
        input: child.stdin.take().ok_or(INVALID)?,
        output: BufReader::new(child.stdout.take().ok_or(INVALID)?),
        request_id: 0,
        pending_login: None,
    };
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
    result.map(|models| Catalog { executable, models })
}

#[cfg(test)]
#[path = "codex_tests.rs"]
mod tests;
