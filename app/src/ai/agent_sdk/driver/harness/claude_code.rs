use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use async_trait::async_trait;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tempfile::NamedTempFile;
use uuid::Uuid;
use warp_cli::agent::Harness;
use warp_terminal::shell::ShellType;
use warpui::{ModelHandle, ModelSpawner};

use crate::ai::ambient_agents::{AmbientAgentTaskId, task::HarnessModelConfig};
use crate::ai::mcp::JSONTransportType;
use crate::server::server_api::ServerApi;
use crate::terminal::CLIAgent;
use warp_managed_secrets::ManagedSecretValue;

use super::super::terminal::{CommandHandle, TerminalDriver};
use super::super::{AgentDriver, AgentDriverError};
use super::json_utils::{read_json_file_or_default, write_json_file};
use super::{
    HarnessCleanupDisposition, HarnessRunner, JSONMCPServer, LocalHarnessRecord,
    LocalHarnessRepository, LocalHarnessResumePayload, LocalHarnessSavePoint, SavePoint,
    ThirdPartyHarness, write_temp_file,
};

pub(crate) struct ClaudeHarness;
#[cfg_attr(not(target_family = "wasm"), async_trait)]
#[cfg_attr(target_family = "wasm", async_trait(?Send))]
impl ThirdPartyHarness for ClaudeHarness {
    fn harness(&self) -> Harness {
        Harness::Claude
    }

    fn cli_agent(&self) -> CLIAgent {
        CLIAgent::Claude
    }

    fn install_docs_url(&self) -> Option<&'static str> {
        Some("https://code.claude.com/docs/en/quickstart")
    }

    fn build_runner(
        &self,
        prompt: &str,
        system_prompt: Option<&str>,
        resumption_prompt: Option<&str>,
        context: Option<&str>,
        working_dir: &Path,
        local_resume: Option<LocalHarnessResumePayload>,
        _task_id: Option<AmbientAgentTaskId>,
        _server_api: Arc<ServerApi>,
        terminal_driver: ModelHandle<TerminalDriver>,
        resolved_env_vars: &HashMap<OsString, OsString>,
        _resolved_secrets: &HashMap<String, ManagedSecretValue>,
        resolved_mcp_servers: &HashMap<String, JSONMCPServer>,
        _third_party_harness_model_config: Option<&HarnessModelConfig>,
    ) -> Result<Box<dyn HarnessRunner>, AgentDriverError> {
        // Prepare the environment config files.
        prepare_claude_environment_config(working_dir, resolved_env_vars).map_err(|error| {
            AgentDriverError::HarnessConfigSetupFailed {
                harness: self.cli_agent().command_prefix().to_owned(),
                error,
            }
        })?;

        // Claude treats the user-turn message as immediate intent, so the resumption preamble
        // and local context are most reliable when prepended directly to the prompt that gets
        // piped into the CLI. Order: resumption_prompt → context → prompt
        let mut parts: Vec<&str> = Vec::new();
        if let Some(preamble) = resumption_prompt
            && !preamble.is_empty()
        {
            parts.push(preamble);
        }
        if let Some(ctx) = context
            && !ctx.is_empty()
        {
            parts.push(ctx);
        }
        parts.push(prompt);
        let owned_prompt = parts.join("\n\n");
        Ok(Box::new(ClaudeHarnessRunner::new(
            self.cli_agent().command_prefix(),
            &owned_prompt,
            system_prompt,
            terminal_driver,
            resolved_mcp_servers,
            local_resume,
        )?))
    }
}

/// Command used to exit claude.
const CLAUDE_EXIT_COMMAND: &str = "/exit";

/// Build the shell command that launches the Claude CLI for a given session and
/// prompt file.
///
/// We pass `--session-id <uuid>` to pin a fresh local session to that id. If
/// `system_prompt_path` is provided, the CLI is told to append its contents to
/// the base system prompt.
fn claude_command(
    cli_name: &str,
    session_id: &Uuid,
    is_resume: bool,
    prompt_path: &str,
    system_prompt_path: Option<&str>,
    mcp_config_path: Option<&str>,
    powershell: bool,
) -> String {
    let quote_path = |path: &str| {
        if powershell {
            format!("'{}'", path.replace('\'', "''"))
        } else {
            format!("'{path}'")
        }
    };
    let session_flag = if is_resume {
        format!("--resume {session_id}")
    } else {
        format!("--session-id {session_id}")
    };
    let mut cmd = format!("{cli_name} {session_flag} --dangerously-skip-permissions");
    if let Some(sp_path) = system_prompt_path {
        let _ = write!(cmd, " --append-system-prompt-file {}", quote_path(sp_path));
    }
    if let Some(mcp_path) = mcp_config_path {
        let _ = write!(cmd, " --mcp-config {}", quote_path(mcp_path));
    }
    let path = quote_path(prompt_path);
    if powershell {
        format!(
            "& {{ $OutputEncoding = [System.Text.UTF8Encoding]::new($false); Get-Content -LiteralPath {path} -Raw -Encoding UTF8 | {cmd} }}"
        )
    } else {
        format!("{cmd} < {path}")
    }
}

/// Runtime state of a [`ClaudeHarnessRunner`].
enum ClaudeRunnerState {
    /// Runner is built but [`HarnessRunner::start`] has not been called yet.
    Preexec,
    /// The harness command is running (or has finished).
    Running,
}

struct ClaudeHarnessRunner {
    command: String,
    powershell_command: String,
    cli_name: String,
    /// Held so the temp file is cleaned up when the runner is dropped.
    _temp_prompt_file: NamedTempFile,
    /// Held so the system prompt temp file is cleaned up when the runner is dropped.
    _temp_system_prompt_file: Option<NamedTempFile>,
    terminal_driver: ModelHandle<TerminalDriver>,
    state: Mutex<ClaudeRunnerState>,
    local_resume: Option<LocalHarnessResumePayload>,
    repository: LocalHarnessRepository,
}

impl ClaudeHarnessRunner {
    #[allow(clippy::too_many_arguments)]
    fn new(
        cli_command: &str,
        prompt: &str,
        system_prompt: Option<&str>,
        terminal_driver: ModelHandle<TerminalDriver>,
        resolved_mcp_servers: &HashMap<String, JSONMCPServer>,
        local_resume: Option<LocalHarnessResumePayload>,
    ) -> Result<Self, AgentDriverError> {
        // Write the prompt to a temp file so we can feed it via stdin redirect,
        // avoiding shell-quoting issues with complex content (e.g. skill instructions).
        let temp_file = write_temp_file("oz_prompt_", prompt, ".txt")?;
        let prompt_path = temp_file.path().display().to_string();

        let session_id = local_resume
            .as_ref()
            .and_then(|resume| resume.session_id)
            .unwrap_or_else(Uuid::new_v4);
        let is_resume = local_resume.as_ref().is_some_and(|resume| resume.is_resume);

        let temp_system_prompt_file = system_prompt
            .map(|sp| write_temp_file("oz_system_prompt_", sp, ".txt"))
            .transpose()?;
        let system_prompt_path = temp_system_prompt_file
            .as_ref()
            .map(|f| f.path().display().to_string());

        let temp_mcp_config_file = (!resolved_mcp_servers.is_empty())
            .then(|| {
                let mcp_json = serialize_claude_mcp_config(resolved_mcp_servers)
                    .map_err(AgentDriverError::ConfigBuildFailed)?;
                write_temp_file("oz_mcp_config_", &mcp_json, ".json")
            })
            .transpose()?;
        let mcp_config_path = temp_mcp_config_file
            .as_ref()
            .map(|f| f.path().display().to_string());

        let repository = LocalHarnessRepository::for_user();
        if let Some(payload) = &local_resume
            && !payload.is_resume
        {
            repository
                .create(LocalHarnessRecord::new(
                    payload.run_id,
                    payload.harness,
                    session_id,
                    &payload.working_dir,
                    payload.transcript.clone(),
                    payload.task_id,
                ))
                .map_err(|error| AgentDriverError::ConfigBuildFailed(anyhow::Error::new(error)))?;
        }

        Ok(Self {
            command: claude_command(
                cli_command,
                &session_id,
                is_resume,
                &prompt_path,
                system_prompt_path.as_deref(),
                mcp_config_path.as_deref(),
                false,
            ),
            powershell_command: claude_command(
                cli_command,
                &session_id,
                is_resume,
                &prompt_path,
                system_prompt_path.as_deref(),
                mcp_config_path.as_deref(),
                true,
            ),
            cli_name: cli_command.to_string(),
            _temp_prompt_file: temp_file,
            _temp_system_prompt_file: temp_system_prompt_file,
            terminal_driver,
            state: Mutex::new(ClaudeRunnerState::Preexec),
            local_resume,
            repository,
        })
    }

    fn persist_local_state(&self, save_point: LocalHarnessSavePoint, terminal: bool) -> Result<()> {
        let Some(payload) = &self.local_resume else {
            return Ok(());
        };
        let mut record = self.repository.read(payload.run_id)?;
        let session_id = payload.session_id.unwrap_or(record.harness_session_id);
        if record.harness_session_id != session_id || record.harness != payload.harness {
            anyhow::bail!("local Claude resume record does not match the running harness");
        }

        let discovered = self.repository.discover_transcript(&record)?;
        let Some((locator, path)) = discovered else {
            record.last_save_point = Some(save_point);
            record.terminal = terminal;
            record.complete = terminal;
            self.repository.update(record.clone(), record.revision)?;
            if terminal {
                anyhow::bail!("Claude transcript was not created before final local save");
            }
            return Ok(());
        };
        self.repository
            .upsert_claude_sessions_index(&record, &path)?;
        record.transcript = Some(locator);
        record.last_save_point = Some(save_point);
        record.terminal = terminal;
        record.complete = terminal;
        self.repository
            .update(record.clone(), record.revision)
            .map(|_| ())
            .map_err(Into::into)
    }
}

#[cfg_attr(not(target_family = "wasm"), async_trait)]
#[cfg_attr(target_family = "wasm", async_trait(?Send))]
impl HarnessRunner for ClaudeHarnessRunner {
    fn harness_name(&self) -> &str {
        &self.cli_name
    }

    async fn start(
        &self,
        foreground: &ModelSpawner<AgentDriver>,
    ) -> Result<CommandHandle, AgentDriverError> {
        let command = self.command.clone();
        let powershell_command = self.powershell_command.clone();
        let terminal_driver = self.terminal_driver.clone();
        log::info!("Claude harness startup: stage=terminal_command event=started");
        let command_handle = match foreground
            .spawn(move |_, ctx| {
                terminal_driver.update(ctx, |driver, ctx| {
                    let command = if matches!(
                        driver.active_session_shell_type(ctx),
                        Some(ShellType::PowerShell)
                    ) {
                        &powershell_command
                    } else {
                        &command
                    };
                    driver.execute_command(command, ctx)
                })
            })
            .await??
            .await
        {
            Ok(command_handle) => command_handle,
            Err(err) => return Err(err),
        };
        log::info!("Claude harness startup: stage=terminal_command event=completed");

        // Only store conversation info once the CLI command has started.
        *self.state.lock() = ClaudeRunnerState::Running;

        Ok(command_handle)
    }

    async fn exit(&self, foreground: &ModelSpawner<AgentDriver>) -> Result<()> {
        log::info!("Sending /exit to Claude Code CLI");
        let terminal_driver = self.terminal_driver.clone();
        foreground
            .spawn(move |_, ctx| {
                terminal_driver.update(ctx, |driver, ctx| {
                    driver.send_text_to_cli(CLAUDE_EXIT_COMMAND.to_string(), ctx);
                });
            })
            .await
            .map_err(|_| anyhow::anyhow!("Agent driver dropped while sending /exit"))
    }

    async fn exit_followup(&self, foreground: &ModelSpawner<AgentDriver>) -> Result<()> {
        let terminal_driver = self.terminal_driver.clone();
        foreground
            .spawn(move |_, ctx| {
                terminal_driver.update(ctx, |driver, ctx| {
                    driver.send_bare_enter_to_cli(ctx);
                });
            })
            .await
            .map_err(|_| anyhow::anyhow!("Agent driver dropped while sending exit follow-up"))
    }

    async fn handle_session_update(&self, _foreground: &ModelSpawner<AgentDriver>) -> Result<()> {
        self.persist_local_state(LocalHarnessSavePoint::SessionStart, false)
    }

    async fn save_conversation(
        &self,
        save_point: SavePoint,
        foreground: &ModelSpawner<AgentDriver>,
    ) -> Result<()> {
        if matches!(save_point, SavePoint::Periodic)
            && !super::has_running_cli_agent(&self.terminal_driver, foreground).await
        {
            log::debug!("Will not save conversation, Claude Code not in progress");
            return Ok(());
        }

        match &*self.state.lock() {
            ClaudeRunnerState::Preexec => {
                log::warn!("save_conversation called before start");
                return Ok(());
            }
            ClaudeRunnerState::Running => {}
        }

        self.persist_local_state(
            match save_point {
                SavePoint::Periodic => LocalHarnessSavePoint::Periodic,
                SavePoint::PostTurn => LocalHarnessSavePoint::PostTurn,
                SavePoint::Final => LocalHarnessSavePoint::Final,
            },
            matches!(save_point, SavePoint::Final),
        )
    }
    async fn cleanup(
        &self,
        _cleanup_disposition: HarnessCleanupDisposition,
        _foreground: &ModelSpawner<AgentDriver>,
    ) -> Result<()> {
        Ok(())
    }
}

pub(crate) fn prepare_claude_environment_config(
    working_dir: &Path,
    resolved_env_vars: &HashMap<OsString, OsString>,
) -> Result<()> {
    let claude_json_path = claude_global_config_path()?;
    let claude_settings_path = claude_config_dir()?.join(CLAUDE_SETTINGS_FILE_NAME);
    let api_key_suffix = resolve_anthropic_api_key_suffix(resolved_env_vars);
    prepare_claude_config(&claude_json_path, working_dir, api_key_suffix.as_deref())?;
    prepare_claude_settings(&claude_settings_path)?;
    Ok(())
}

// This function is used specifically for determining where to land `.claude.json`.
fn claude_global_config_path() -> Result<PathBuf> {
    if let Ok(dir) = std::env::var("CLAUDE_CONFIG_DIR")
        && !dir.is_empty()
    {
        return Ok(PathBuf::from(dir).join(CLAUDE_JSON_FILE_NAME));
    }

    home_dir_for_claude_config()
        .map(|home| home.join(CLAUDE_JSON_FILE_NAME))
        .ok_or_else(|| anyhow::anyhow!("could not determine home directory"))
}

fn home_dir_for_claude_config() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(home_dir) = std::env::var_os("HOME") {
        if !home_dir.is_empty() {
            return Some(PathBuf::from(home_dir));
        }
    }

    dirs::home_dir()
}

fn claude_config_dir() -> Result<PathBuf> {
    if let Ok(dir) = std::env::var("CLAUDE_CONFIG_DIR") {
        return Ok(PathBuf::from(dir));
    }
    dirs::home_dir()
        .map(|home| home.join(".claude"))
        .ok_or_else(|| anyhow::anyhow!("could not determine home directory"))
}

fn prepare_claude_config(
    claude_json_path: &Path,
    working_dir: &Path,
    api_key_suffix: Option<&str>,
) -> Result<()> {
    let mut claude_config: ClaudeConfig = read_json_file_or_default(claude_json_path)?;
    claude_config.has_completed_onboarding = true;
    claude_config.lsp_recommendation_disabled = true;
    claude_config
        .projects
        .entry(working_dir.to_string_lossy().into_owned())
        .or_default()
        .has_trust_dialog_accepted = true;
    if let Some(suffix) = api_key_suffix {
        let responses = claude_config
            .custom_api_key_responses
            .get_or_insert_with(CustomApiKeyResponses::default);
        if !responses.approved.iter().any(|s| s == suffix) {
            responses.approved.push(suffix.to_owned());
        }
    }
    write_json_file(
        claude_json_path,
        &claude_config,
        "Failed to serialize Claude config",
    )?;
    Ok(())
}

fn prepare_claude_settings(claude_settings_path: &Path) -> Result<()> {
    let mut settings: ClaudeSettings = read_json_file_or_default(claude_settings_path)?;
    settings.skip_dangerous_mode_permission_prompt = true;
    write_json_file(
        claude_settings_path,
        &settings,
        "Failed to serialize Claude settings",
    )?;
    Ok(())
}

const ANTHROPIC_API_KEY_ENV: &str = "ANTHROPIC_API_KEY";
const CLAUDE_JSON_FILE_NAME: &str = ".claude.json";
const CLAUDE_SETTINGS_FILE_NAME: &str = "settings.json";
const ANTHROPIC_API_KEY_SUFFIX_LEN: usize = 20;

#[derive(Default, Deserialize, Serialize, Debug)]
#[serde(rename_all = "camelCase")]
struct ClaudeConfig {
    #[serde(default)]
    has_completed_onboarding: bool,
    #[serde(default)]
    lsp_recommendation_disabled: bool,
    #[serde(default)]
    projects: HashMap<String, ClaudeProjectConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    custom_api_key_responses: Option<CustomApiKeyResponses>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

#[derive(Default, Deserialize, Serialize, Debug)]
#[serde(rename_all = "camelCase")]
struct CustomApiKeyResponses {
    #[serde(default)]
    approved: Vec<String>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

#[derive(Default, Deserialize, Serialize, Debug)]
#[serde(rename_all = "camelCase")]
struct ClaudeProjectConfig {
    #[serde(default)]
    has_trust_dialog_accepted: bool,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

#[derive(Default, Deserialize, Serialize, Debug)]
#[serde(rename_all = "camelCase")]
struct ClaudeSettings {
    #[serde(default)]
    skip_dangerous_mode_permission_prompt: bool,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

/// Try to get the last 20 chars of the ANTHROPIC_API_KEY, where 20 chars is the
/// suffix length that Claude Code truncates keys to.
fn resolve_anthropic_api_key_suffix(
    resolved_env_vars: &HashMap<OsString, OsString>,
) -> Option<String> {
    // Worker-injected process env wins.
    if let Ok(key) = std::env::var(ANTHROPIC_API_KEY_ENV)
        && !key.is_empty()
    {
        return suffix_of(&key).map(str::to_owned);
    }
    // Otherwise use the resolved value from the secrets map.
    resolved_env_vars
        .get(OsStr::new(ANTHROPIC_API_KEY_ENV))
        .and_then(|v| v.to_str())
        .and_then(suffix_of)
        .map(str::to_owned)
}

fn suffix_of(key: &str) -> Option<&str> {
    if key.len() >= ANTHROPIC_API_KEY_SUFFIX_LEN {
        key.get(key.len() - ANTHROPIC_API_KEY_SUFFIX_LEN..)
    } else {
        None
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeMcpConfig {
    mcp_servers: HashMap<String, ClaudeMcpServerEntry>,
}

#[derive(Serialize)]
#[serde(tag = "type")]
enum ClaudeMcpServerEntry {
    #[serde(rename = "stdio")]
    Stdio {
        command: String,
        args: Vec<String>,
        #[serde(skip_serializing_if = "HashMap::is_empty")]
        env: HashMap<String, String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
    },
    #[serde(rename = "http")]
    Http {
        url: String,
        #[serde(skip_serializing_if = "HashMap::is_empty")]
        headers: HashMap<String, String>,
    },
}

impl ClaudeMcpServerEntry {
    fn from_json_mcp_server(server: &JSONMCPServer) -> Self {
        match &server.transport_type {
            JSONTransportType::CLIServer {
                command,
                args,
                env,
                working_directory,
            } => Self::Stdio {
                command: command.clone(),
                args: args.clone(),
                env: env.clone(),
                cwd: working_directory.clone(),
            },
            JSONTransportType::SSEServer { url, headers } => Self::Http {
                url: url.clone(),
                headers: headers.clone(),
            },
        }
    }
}

/// Serialize resolved MCP servers into Claude Code's `--mcp-config` JSON format.
///
/// Produces `{ "mcpServers": { "name": { "type": "stdio"|"http", ... }, ... } }`.
pub(crate) fn serialize_claude_mcp_config(
    servers: &HashMap<String, JSONMCPServer>,
) -> Result<String> {
    let config = ClaudeMcpConfig {
        mcp_servers: servers
            .iter()
            .map(|(name, server)| {
                (
                    name.clone(),
                    ClaudeMcpServerEntry::from_json_mcp_server(server),
                )
            })
            .collect(),
    };
    serde_json::to_string_pretty(&config).context("Failed to serialize Claude MCP config")
}

#[cfg(test)]
#[path = "claude_code_tests.rs"]
mod tests;
