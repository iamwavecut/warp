use std::collections::HashMap;
use std::ffi::OsString;
use std::fmt;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use tempfile::NamedTempFile;
use warp_cli::agent::Harness;
use warpui::{ModelHandle, ModelSpawner, SingletonEntity};

use crate::ai::ambient_agents::{AmbientAgentTaskId, task::HarnessModelConfig};
use crate::ai::mcp::JSONMCPServer;
use crate::server::server_api::ServerApi;
use crate::terminal::CLIAgent;
use crate::terminal::cli_agent_sessions::{CLIAgentSessionStatus, CLIAgentSessionsModel};
use crate::util::path::resolve_executable;
use warp_cli::{OZ_CLI_ENV, OZ_HARNESS_ENV, OZ_PARENT_RUN_ID_ENV, OZ_RUN_ID_ENV};
use warp_managed_secrets::ManagedSecretValue;

use super::terminal::{CommandHandle, TerminalDriver};
use super::{AgentDriver, AgentDriverError};

pub(crate) mod acp;
pub(crate) mod claude_code;
mod codex;
pub(crate) mod exit_escalation;
mod gemini;
mod json_utils;
mod local_resume;
pub(super) mod save_coordinator;
pub(crate) use claude_code::ClaudeHarness;
use codex::CodexHarness;
use gemini::GeminiHarness;
pub(crate) use local_resume::{
    LocalHarnessRecord, LocalHarnessRepository, LocalHarnessResumeError, LocalHarnessResumePayload,
    LocalHarnessSavePoint, TranscriptLocator, TranscriptRoot, resume_cli_help_is_compatible,
};

/// Trait for third-party agent harnesses that execute prompts via their own CLIs.
///
/// Each new external harness (e.g. Claude, Codex) implements this for local CLI-backed agents.
#[cfg_attr(not(target_family = "wasm"), async_trait)]
#[cfg_attr(target_family = "wasm", async_trait(?Send))]
pub(crate) trait ThirdPartyHarness: Send + Sync {
    /// Returns the [`Harness`] variant this implementation corresponds to.
    fn harness(&self) -> Harness;

    /// Returns the CLIAgent type associated with this harness.
    fn cli_agent(&self) -> CLIAgent;

    fn drives_cli_agent_session(&self) -> bool {
        true
    }

    /// URL to install instructions for this harness's CLI, surfaced in the
    /// default [`validate`] impl when the CLI is not on `PATH`.
    fn install_docs_url(&self) -> Option<&'static str> {
        None
    }

    /// Validate that the harness is ready to run. Default impl checks that the
    /// CLI is installed on `PATH`; override for additional checks.
    fn validate(&self) -> Result<(), AgentDriverError> {
        validate_cli_installed(self.cli_agent().command_prefix(), self.install_docs_url())
    }

    /// Optional read-only command that checks local CLI credentials before the
    /// main harness command starts.
    fn auth_check_command(&self) -> Option<String> {
        None
    }

    /// Plaintext markers that indicate the running local harness cannot make
    /// successful provider API requests.
    fn runtime_error_patterns(&self) -> &'static [&'static str] {
        &[]
    }

    fn runtime_error_patterns_for_run(&self) -> Vec<String> {
        self.runtime_error_patterns()
            .iter()
            .map(|pattern| (*pattern).to_owned())
            .collect()
    }

    /// Build a runner for executing this harness with the given prompt.
    ///
    /// Responsible for all harness-specific setup: writing config files (auth,
    /// trust, system prompt, MCP, etc.) and constructing the runner that will
    /// execute the CLI command.
    ///
    /// `resolved_env_vars` contains already-resolved secret env vars (worker
    /// env > typed secrets > raw values precedence already applied).
    ///
    /// `resolved_secrets` provides the raw typed managed secrets so harnesses
    /// can read structured fields (e.g. `base_url`) without relying on env vars.
    ///
    #[allow(clippy::too_many_arguments)]
    fn build_runner(
        &self,
        prompt: &str,
        system_prompt: Option<&str>,
        resumption_prompt: Option<&str>,
        context: Option<&str>,
        working_dir: &Path,
        local_resume: Option<LocalHarnessResumePayload>,
        task_id: Option<AmbientAgentTaskId>,
        server_api: Arc<ServerApi>,
        terminal_driver: ModelHandle<TerminalDriver>,
        resolved_env_vars: &HashMap<OsString, OsString>,
        resolved_secrets: &HashMap<String, ManagedSecretValue>,
        resolved_mcp_servers: &HashMap<String, JSONMCPServer>,
        third_party_harness_model_config: Option<&HarnessModelConfig>,
    ) -> Result<Box<dyn HarnessRunner>, AgentDriverError>;
}

/// Harness type for driver dispatch.
pub(crate) enum HarnessKind {
    Oz,
    /// Third-party CLI-backed harness (e.g. Claude, Gemini).
    ThirdParty(Box<dyn ThirdPartyHarness>),
    /// Harnesses that exist in the shared CLI enum but are not supported by the
    /// standalone agent driver.
    Unsupported(Harness),
}

impl HarnessKind {
    /// Corresponding [`Harness`] enum value.
    pub(crate) fn harness(&self) -> Harness {
        match self {
            HarnessKind::Oz => Harness::Oz,
            HarnessKind::ThirdParty(h) => h.harness(),
            HarnessKind::Unsupported(harness) => *harness,
        }
    }
}

impl fmt::Debug for HarnessKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Use the `Display` method on the [`Harness`] enum.
        write!(f, "{}", self.harness())
    }
}

/// Build a [`HarnessKind`] for the given [`Harness`].
///
/// We shouldn't ever get a `--harness unknown` here because clap should handle
/// it.
pub(crate) fn harness_kind(harness: Harness) -> Result<HarnessKind, AgentDriverError> {
    match harness {
        Harness::Oz => Ok(HarnessKind::Oz),
        Harness::Claude => Ok(HarnessKind::ThirdParty(Box::new(ClaudeHarness))),
        Harness::Codex => Ok(HarnessKind::ThirdParty(Box::new(CodexHarness))),
        Harness::OpenCode => Ok(HarnessKind::Unsupported(Harness::OpenCode)),
        Harness::Pi | Harness::Antigravity => Ok(HarnessKind::ThirdParty(Box::new(
            acp::AcpHarness::from_manifest(harness)?,
        ))),
        Harness::Gemini => Ok(HarnessKind::ThirdParty(Box::new(GeminiHarness))),
        Harness::Unknown => Err(AgentDriverError::InvalidRuntimeState),
    }
}

pub(crate) fn harness_kind_with_transport(
    harness: Harness,
    transport: warp_cli::agent::HarnessTransport,
) -> Result<HarnessKind, AgentDriverError> {
    match transport {
        warp_cli::agent::HarnessTransport::Pty => harness_kind(harness),
        warp_cli::agent::HarnessTransport::Acp => Ok(HarnessKind::ThirdParty(Box::new(
            acp::AcpHarness::from_manifest(harness)?,
        ))),
    }
}

/// Returns the harness's auth-check preflight command, if any.
///
/// The viewer uses this to recognize preflight blocks via exact string
/// equality (so they stay grouped under "Set up environment commands"
/// rather than being mistaken for the main harness invocation, which
/// shares the same CLI prefix).
///
/// Returns `None` for [`Harness::Oz`], for unsupported harnesses, and
/// for any third-party harness whose `auth_check_command` returns `None`
/// (e.g. Gemini today).
pub(crate) fn auth_check_command_for(harness: Harness) -> Option<String> {
    let HarnessKind::ThirdParty(third_party) = harness_kind(harness).ok()? else {
        return None;
    };
    third_party.auth_check_command()
}

/// Check that `cli` is installed and on PATH, returning a `HarnessSetupFailed`
/// error with an optional install-docs link when it isn't.
pub(crate) fn validate_cli_installed(
    cli: &str,
    install_docs_url: Option<&str>,
) -> Result<(), AgentDriverError> {
    if resolve_executable(cli).is_none() {
        let mut reason = format!("'{cli}' CLI not found on your machine.");
        if let Some(url) = install_docs_url {
            reason.push_str(&format!(" Install it first: {url}"));
        }
        return Err(AgentDriverError::HarnessSetupFailed {
            harness: cli.into(),
            reason,
        });
    }
    Ok(())
}

fn task_env_vars_for_harness_name(
    task_id: Option<&AmbientAgentTaskId>,
    parent_run_id: Option<&str>,
    selected_harness: Harness,
) -> HashMap<OsString, OsString> {
    let mut env_vars = HashMap::with_capacity(4);

    if let Some(id) = task_id {
        env_vars.insert(
            OsString::from(OZ_RUN_ID_ENV),
            OsString::from(id.to_string()),
        );
    }

    if let Some(parent_run_id) = parent_run_id.filter(|id| !id.is_empty()) {
        env_vars.insert(
            OsString::from(OZ_PARENT_RUN_ID_ENV),
            OsString::from(parent_run_id),
        );
    }

    env_vars.insert(
        OsString::from(OZ_CLI_ENV),
        OsString::from(std::env::current_exe().unwrap_or_else(|_| "warp".into())),
    );
    // `OZ_HARNESS` is consumed by local child-orchestration diagnostics.
    env_vars.insert(
        OsString::from(OZ_HARNESS_ENV),
        OsString::from(selected_harness.to_string()),
    );
    env_vars
}

pub(crate) fn task_env_vars(
    task_id: Option<&AmbientAgentTaskId>,
    parent_run_id: Option<&str>,
    selected_harness: Harness,
) -> HashMap<OsString, OsString> {
    task_env_vars_for_harness_name(task_id, parent_run_id, selected_harness)
}

fn antigravity_gateway_model<'a>(
    url: Option<&str>,
    protocol: Option<&str>,
    model: &'a str,
) -> Option<&'a str> {
    (url.is_some_and(|s| !s.trim().is_empty())
        && protocol.unwrap_or("openai") == "openai"
        && model != "default")
        .then_some(model)
}

/// Returns environment variables that configure the model for a third-party harness.
/// Returns an empty map for Oz or when no model is specified.
///
/// We use the `ANTHROPIC_MODEL` env var rather than the `--model` CLI flag because
/// the env var is the most reliable mechanism and avoids precedence conflicts with
/// Claude Code's `settings.json`.
pub(crate) fn harness_model_env_vars(
    selected_harness: Harness,
    third_party_harness_model_config: Option<&HarnessModelConfig>,
) -> HashMap<OsString, OsString> {
    let mut env_vars = HashMap::new();
    let Some(model_id) = third_party_harness_model_config
        .map(|config| config.model_id.as_str())
        .filter(|id| !id.is_empty())
    else {
        return env_vars;
    };

    match selected_harness {
        Harness::Claude => {
            env_vars.insert(OsString::from("ANTHROPIC_MODEL"), OsString::from(model_id));
            // The local ACP adapter needs to register non-default model IDs too.
            // Claude's PTY CLI ignores this adapter-specific environment variable.
            if model_id != "default" {
                env_vars.insert(
                    OsString::from("ANTHROPIC_CUSTOM_MODEL_OPTION"),
                    OsString::from(model_id),
                );
            }
        }
        Harness::Antigravity => {
            // The CLI owns provider selection and credentials. Only narrow its model for this run.
            if let Some(model) = antigravity_gateway_model(
                std::env::var("AGY_LLM_GATEWAY_URL").ok().as_deref(),
                std::env::var("AGY_LLM_GATEWAY_WIRE_PROTOCOL")
                    .ok()
                    .as_deref(),
                model_id,
            ) {
                env_vars.insert("AGY_LLM_GATEWAY_MODELS".into(), model.into());
                env_vars.insert("AGY_LLM_GATEWAY_WIRE_PROTOCOL".into(), "openai".into());
            }
        }
        Harness::Oz
        | Harness::OpenCode
        | Harness::Gemini
        | Harness::Codex
        | Harness::Pi
        | Harness::Unknown => {}
    }

    env_vars
}

/// Indicates when the harness conversation is being saved.
/// Implementations may use this to customize the saved data, such as
/// recording additional metadata on completion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SavePoint {
    /// A periodic auto-save to minimize data loss.
    Periodic,
    /// The final save of conversation state, after the harness has completed.
    Final,
    /// A save after the harness reports it finished an agent turn.
    PostTurn,
}

/// Controls how much harness-owned state should survive cleanup after the CLI
/// exits.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum HarnessCleanupDisposition {
    /// Tear down all harness-owned resume and wake state.
    DropResumptionState,
    /// The harness exited cleanly and its final save completed, so wake/resume
    /// state may be preserved if the harness-specific runtime also considers
    /// the run complete.
    PreserveResumptionStateIfSupported,
}

/// Stateful per-run representation of an external harness produced
/// by [`ThirdPartyHarness::build_runner`].
///
/// All `HarnessRunner` methods take `&self` as a parameter, but may mutate internal
/// state. There are no `&mut self` methods, as this would require that the `AgentDriver`
/// store the runner in a mutex and lock it across `await` points.
///
/// The driver uses this to manage the lifecycle of a particular third-party harness.
#[cfg_attr(not(target_family = "wasm"), async_trait)]
#[cfg_attr(target_family = "wasm", async_trait(?Send))]
pub(crate) trait HarnessRunner: Send + Sync {
    /// Name of the local CLI command this runner starts.
    fn harness_name(&self) -> &str;

    fn drives_native_conversation(&self) -> bool {
        false
    }

    fn is_settling_turn(&self) -> bool {
        false
    }

    /// Start the harness command in the local terminal.
    ///
    /// Returns a [`CommandHandle`] that resolves to the exit code. The runner
    /// stores the conversation ID and block ID internally for use in
    /// [`save_conversation`].
    async fn start(
        &self,
        foreground: &ModelSpawner<AgentDriver>,
    ) -> Result<CommandHandle, AgentDriverError>;

    /// Save the current local conversation state.
    async fn save_conversation(
        &self,
        save_point: SavePoint,
        foreground: &ModelSpawner<AgentDriver>,
    ) -> Result<()>;

    /// Gracefully ask the harness to exit.
    async fn exit(&self, foreground: &ModelSpawner<AgentDriver>) -> Result<()>;

    fn waits_for_windows_acp_exit(&self) -> bool {
        false
    }

    /// Retry a dropped exit write or accept a default confirmation after [`Self::exit`].
    async fn exit_followup(&self, _foreground: &ModelSpawner<AgentDriver>) -> Result<()> {
        Ok(())
    }

    /// Handle a CLI session update such as a prompt submit or completed tool use.
    async fn handle_session_update(&self, _foreground: &ModelSpawner<AgentDriver>) -> Result<()> {
        Ok(())
    }

    /// Clean up any harness-owned background state after the harness exits.
    async fn cleanup(
        &self,
        _cleanup_disposition: HarnessCleanupDisposition,
        _foreground: &ModelSpawner<AgentDriver>,
    ) -> Result<()> {
        Ok(())
    }
}

/// Returns `true` if the terminal tracked by `terminal_driver` has a CLI agent session
/// that is currently in progress.
pub(crate) async fn has_running_cli_agent(
    terminal_driver: &ModelHandle<TerminalDriver>,
    foreground: &ModelSpawner<AgentDriver>,
) -> bool {
    matches!(
        cli_agent_session_status(terminal_driver, foreground).await,
        Some(CLIAgentSessionStatus::InProgress)
    )
}

/// Returns the tracked CLI agent session status for the terminal, if any.
pub(crate) async fn cli_agent_session_status(
    terminal_driver: &ModelHandle<TerminalDriver>,
    foreground: &ModelSpawner<AgentDriver>,
) -> Option<CLIAgentSessionStatus> {
    let driver = terminal_driver.clone();
    foreground
        .spawn(move |_, ctx| {
            let terminal_view_id = driver.as_ref(ctx).terminal_view().id();
            CLIAgentSessionsModel::handle(ctx)
                .as_ref(ctx)
                .session(terminal_view_id)
                .map(|session| session.status.clone())
        })
        .await
        .ok()
        .flatten()
}

/// Create a [`NamedTempFile`] with the given prefix and write `content` into it.
///
/// Used by third-party harnesses to stage prompts / system prompts on disk
/// before launching the CLI, avoiding shell-quoting issues with complex input.
pub(super) fn write_temp_file(
    prefix: &str,
    content: &str,
    suffix: &str,
) -> Result<NamedTempFile, AgentDriverError> {
    let mut file = tempfile::Builder::new()
        .prefix(prefix)
        .suffix(suffix)
        .tempfile()
        .map_err(|e| {
            AgentDriverError::ConfigBuildFailed(anyhow::anyhow!(
                "Failed to create temp file '{prefix}': {e}"
            ))
        })?;
    file.write_all(content.as_bytes()).map_err(|e| {
        AgentDriverError::ConfigBuildFailed(anyhow::anyhow!(
            "Failed to write temp file '{prefix}': {e}"
        ))
    })?;
    Ok(file)
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
