# Codex and local model import

## Implementation plan

1. Keep Settings → AI → LLM providers as the entry point. Keep manual provider editing available. Start all external work on demand.
2. Connect to the installed Codex app-server over child process pipes. Ask for the current account before starting device authorization. Reuse an existing ChatGPT login. Let Codex store and refresh credentials. Show a temporary code and a trusted verification link. Handle cancellation, timeout, failure and retry.
3. Save visible Codex model IDs locally. Add them to the built-in Warp agent selector. Route requests to Codex over stdio. Keep the conversation and tool execution in Warp.
4. Scan known user configuration files only on request. Interpret Pi and Oh My Pi as separate sources. Support OpenCode providers with explicit endpoints. Translate only known protocols and explicit model IDs. Show skipped sources and unsupported configurations.
5. Present a review step with source, provider, protocol, destination and selectable models. Import only the confirmed selection. Exclude credentials, environment bindings, commands and headers. Check live provider and secure key names before saving. Keep the preview on errors. Refresh native model selection after a successful write.
6. Review both paths against this plan and the local-first constraints. Verify focused cases and the production bundle. Install the verified app, publish master and clean temporary outputs.

## Checklist

### Intake

- [x] Compare master with both remotes and check for local changes.
- [x] Locate the provider editor, secure key map, catalog refresh and session creation.
- [x] Check the installed harnesses and the official Codex device flow.
- [x] Record the design and acceptance criteria before implementation.

### Codex

- [x] Add explicit connect and refresh actions.
- [x] Start a private stdio process outside project directories.
- [x] Initialize the protocol and inspect the account without importing credentials.
- [x] Display the device code only while the matching login is pending.
- [x] Limit the verification link to the OpenAI device page.
- [x] Handle cancellation, view disposal, timeouts, missing CLI and malformed replies.
- [x] Read all visible model pages and deduplicate safe model identifiers.
- [x] Remove the separate launch buttons, folder prompt and new session menu shortcut.
- [x] Update the agent model selector on login, refresh, removal and restart.
- [x] Enable agent commands with only Codex configured.
- [x] Preserve BYOK providers and distinguish their IDs from Codex IDs.
- [x] Stream model output into the existing agent conversation.
- [x] Restore text, function calls and results from local history.
- [x] Forward only advertised tool requests through Warp's existing checks.
- [x] Keep Codex credentials out of Warp and reject unavailable routes.
- [x] Remove the local catalog without signing out of the CLI.

### Import

- [x] Bound local reads and reject nonregular files and symlinks.
- [x] Parse Pi JSON, Oh My Pi YAML and OpenCode JSON.
- [x] Map model-level protocols and group compatible entries.
- [x] Validate endpoint URLs and identifiers before preview.
- [x] Exclude auth files, secrets, header values, environment references and scripts.
- [x] Report missing, unreadable, malformed and unsupported input safely.
- [x] Provide model selection, review, cancel and explicit import controls.
- [x] Check live configuration and key collisions, including repeated imports.
- [x] Persist in one settings update and refresh the editor and model list.
- [x] Document supported formats and credential setup.

### Review and delivery

- [x] Review the complete diff against the plan and resolve findings.
- [x] Review user interactions, cancellation, failure recovery and preservation of local settings.
- [x] Run focused regression tests and formatting checks.
- [x] Build the production macOS bundle with the pinned packager.
- [x] Check executable identity, signatures and installed bytes.
- [x] Remove temporary artifacts and record disk use.
- [x] Commit and verify fork/master.

## Review findings

- Replaced the old Codex deep-link dialog. It depended on a server-selected model and could submit a sample prompt.
- Corrected the original integration. A separate terminal launcher did not meet the agent selector requirement. The selector and native request path now share the same saved catalog.
- Normalized the Anthropic path for Pi clients. Their SDK appends `/v1/messages`, while Warp appends `/messages`.
- Reserved secure key names during preview and rechecked them before the single settings write.
- Kept the device code out of persisted settings, logs, actions and the browser URL. A generation check discards stale callbacks.

## Verification results

- The original import and device flow checks passed. The original CLI launcher has been removed.
- Six focused tests passed, including the opt-in live request. The installed CLI used its existing ChatGPT login. The built-in agent received the selected model ID, the text `WARP_OK` and the completion event.
- The selector test covers immediate refresh, a Codex-only catalog, startup reconstruction, a custom provider named Codex and removal. The tool test covers request validation and replay of a simulated result.
- The device flow used a simulated server. The checks did not include a new device authorization, manual GUI interaction or live shell execution.
- The arm64 production executable and bundle had the same Mach-O UUID. The bundle and installed app passed strict signature checks. Their executable bytes matched.
- Removed the temporary test build, packager, logs, schema and debug plug-in. Free space increased by 3.78 GiB. Retained the release bundle and the previous installation for the running session and rollback.
