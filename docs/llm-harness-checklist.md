# Codex and local model import

## Implementation plan

1. Keep Settings → AI → LLM providers as the entry point. Keep manual provider editing available. Start all external work on demand.
2. Connect to the installed Codex app-server over child process pipes. Ask for the current account before starting device authorization. Reuse an existing ChatGPT login. Let Codex store and refresh credentials. Show a temporary code and a trusted verification link. Handle cancellation, timeout, failure and retry.
3. Read the current visible model catalog from Codex. Use the selected model to start an interactive Codex terminal in a folder the user chooses. Preserve the active tab and the user's CLI permission settings. Keep the Codex subscription separate from HTTP providers and the native agent.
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
- [x] Link the new session menu to Codex models. Let the user select a model and a directory.
- [x] Start a new terminal tab without replacing the current session or writing a startup configuration.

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
- Used a transient tab configuration. The regular session setup path also saves a startup file and replaces the current tab.
- Normalized the Anthropic path for Pi clients. Their SDK appends `/v1/messages`, while Warp appends `/messages`.
- Reserved secure key names during preview and rechecked them before the single settings write.
- Kept the device code out of persisted settings, logs, actions and the browser URL. A generation check discards stale callbacks.

## Verification results

- Formatting passed. All eight tests under `settings_view::ai_page::connections` passed.
- A read-only check of the installed Codex CLI found an existing ChatGPT login and nine visible models. No prompt was sent.
- A simulated CLI exercised device authorization and pagination. The check did not switch accounts, complete a new browser login or import user settings.
- The optimized macOS arm64 build used cargo-bundle 0.11.0 from the pinned revision. The compiled and packaged Mach-O UUIDs matched.
- Both app signatures passed verification. The installed and packaged executables matched byte for byte.
- Cleanup removed the isolated test target, temporary packager, logs and debug dock plugin. Available space increased by 3.87 GiB.
- The production bundle and installed app remain. Running sessions retain the previous app until the user restarts it.
