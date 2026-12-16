# Repository Agent Instructions

## Scope

These instructions apply to the whole repository. They specialize the global
agent instructions for this local-first fork of Warp.

Use `master` as the canonical working branch for this fork. Do not create or
revive the old `local-byok` branch.

Use paths relative to the repository root in this file. Do not add local
absolute paths to `AGENTS.md`.

Routine fork maintenance should use the primary clean `master` checkout
directly. Do not create temporary Codex/automation worktrees or backup branches
for no-op audits, fast-forward upkeep, or ordinary upstream sync preparation;
use a short-lived branch only when isolation is explicitly needed to protect
active local work.

## Context Maintenance

When the user gives durable repository-specific context, workflow constraints,
or fork invariants, update this file in the same turn when that context should
guide future work. Keep updates concise and scoped to this repository.

When the user asks for a repo-wide cleanup or migration, do not arbitrarily
split the work into future phases. Continue within the current session until the
requested end state is reached or a concrete blocker is found. Keep the build
green as the boundary for safe progress.

Do not run verification commands such as tests, `cargo fmt`, `cargo fmt --check`,
`cargo check`, builds, or linting until all requested business/code changes for
the current work item are complete. Verification is the final phase, not an
interleaved step, unless the user explicitly asks for an early diagnostic run.

At the end of every work iteration on this fork, include a copyable launch
command relative to the repository root:

```sh
open target/debug/bundle/osx/WarpOss.app
```

## Fork Goal

This fork is an experimental local-first build of Warp. Local behavior is the
product default, not an optional mode. New code should not introduce a product
split between local and hosted/cloud workflows.

The app must work:

- without mandatory login or registration;
- without Firebase anonymous user creation;
- without manufacturer data collection, event upload, or remote incident upload;
- without Warp cloud/protobuf endpoints for custom AI providers;
- without Warp account, cloud, billing, subscription, quota, paywall, referral,
  Teams, Shared Blocks, or Warp Drive UI;
- without proprietary hosted Warp agent/server auth flows;
- with MCP and local tooling preserved;
- with local and non-cloud AI UX available where possible;
- with BYOK and custom OpenAI-compatible providers as the primary provider path.

## Core Local-First Policy

Keep these surfaces disabled, hidden, or removed as appropriate:

- login, account registration, browser auth, and device auth;
- Firebase anonymous user creation;
- Warp cloud and Warp Drive cloud sync;
- manufacturer/product data collection, event persistence, event upload, remote
  incident upload, and related placeholders must be removed, not stubbed;
- billing, subscription, Stripe, upgrade, usage pricing, quotas, and paywalls;
- cloud conversation storage;
- hosted/proprietary Warp agent server auth flows;
- Warp server API-key authentication and management surfaces;
- Teams, Referrals, Shared Blocks, Warp Drive, Cloud Platform, Cloud
  Environments, Slack/community links, feedback links, invite-a-friend links,
  logout, settings sync, and plan/free labels in visible UI.

Preserve or re-enable these surfaces through local workflows:

- terminal UX and local session management;
- vertical tabs/sidebar and local agent status surfaces;
- MCP;
- local tools;
- BYOK/custom-provider key configuration;
- OpenAI-compatible custom providers;
- local inference, local storage, local tools, MCP, or direct provider flows
  whenever they can reasonably replace a hosted dependency.

Do not spoof paid-plan state globally. Unlock local/non-cloud AI UX directly at
the relevant gates instead of making billing metadata appear paid, because that
can reintroduce billing and upgrade surfaces.

Keep the distinction clear:

- `api_key_env_var` for custom providers is allowed and expected.
- `FeatureFlag::APIKeyAuthentication` and `FeatureFlag::APIKeyManagement` are
  Warp server/API auth surfaces and must stay off.

## Local User And UI Rules

The former account settings surface is a local `User` surface. It should show
the local system user's display name when available and fall back to the system
username. It must never fall back to Warp test-user identity strings.

User-visible account/cloud UI should be removed from the visible interface
rather than merely made inert. Do not expose Account, Plan, Free, upgrade,
billing, Settings Sync, Logout, referrals, invite-a-friend, Slack, feedback,
Teams, Shared Blocks, Warp Drive, Cloud Platform, Environments, or Warp
server/API-key management entry points.

AI provider settings should expose only `LLM providers` for custom/local
provider configuration:

- one provider name (`Provider ID`) for the endpoint/model pool; no separate title or alias;
- base URL and protocol (OpenAI Chat Completions, OpenAI Responses, or Anthropic Messages);
- per-endpoint prompt caching, enabled by default;
- model IDs;
- optional direct API key stored securely;
- optional API-key environment variable.

If the env-var field starts with `$`, strip the `$` and resolve that environment
variable at request time. Do not restore the legacy proprietary key-only
provider UI.

Compact model selectors should identify custom models by provider and model
name only, such as `provider / model`. The provider name is also used in persisted
model IDs and secure-key lookup. Ignore legacy `alias` settings without renaming
the provider. Keep the OpenAI-compatible `base_url` in
settings and config surfaces; do not expose it in picker labels or other
space-constrained AI model UI.

## Cargo Features

File: `app/Cargo.toml`

Default builds are local-first. Login skipping, Firebase anonymous-user
skipping, and solo-user BYOK behavior are unconditional source behavior, not
build-mode switches.

The `local_only` feature may remain only as a compatibility alias for older
commands:

```toml
local_only = []
```

Do not add new `local_only` source-level branches. If behavior belongs in this
fork, make it unconditional. If compatibility commands still use
`--features local_only`, they must produce the same local-first artifact as a
default build.

## Feature Flags

File: `app/src/lib.rs`

`init_feature_flags()` should force cloud, hosted, account, billing, auth,
manufacturer data collection, and remote incident upload flags off
unconditionally for this fork.

Keep local agent-management and vertical-tab/sidebar surfaces available when
they are backed by local state. Do not disable MCP wholesale.

Cloud/hosted/account flags that should stay off include:

- `CloudObjects`
- `CloudMode*`
- `CloudConversations`
- `CloudEnvironments`
- `ScheduledAmbientAgents`
- hosted-only `AmbientAgents*` flags such as RTC or image upload
- `SshRemoteServer`
- shared-session flags
- `ForceLogin`
- `APIKeyAuthentication`
- `APIKeyManagement`
- `UsageBasedPricing`
- remote incident upload flags
- manufacturer data collection flags

## Custom Provider Path

Relevant files:

- `app/src/ai/agent/api/direct_openai.rs`
- `app/src/ai/agent/api.rs`
- `app/src/ai/agent/api/impl.rs`
- `app/src/settings/ai.rs`
- `app/src/settings_view/ai_page.rs`

Custom model IDs use:

```text
custom/<provider-name>/<model-id>
```

Custom providers must send requests directly according to `api_type`:

- `open_ai_compatible`: `POST <base_url>/chat/completions` (legacy default);
- `open_ai_responses`: `POST <base_url>/responses`, with `store = false`;
- `anthropic_messages`: `POST <base_url>/messages`.

OpenAI protocols use optional Bearer auth. Anthropic uses optional `x-api-key`
and `anthropic-version`; model discovery must use the selected protocol's auth.
`prompt_caching` defaults to true for each endpoint. This means provider-side
prompt-prefix reuse, never local replay of generated answers. Anthropic requests
automatic ephemeral caching when enabled and omits cache control when disabled.
Responses uses implicit caching by default; disabling requires support for
explicit-only cache mode without breakpoints (OpenAI GPT-5.6+). Do not silently
retry rejected cache-off requests with caching enabled. Chat Completions has no
standard cache-off control; expose that limitation in settings.

This path must bypass Warp cloud/protobuf `/ai/multi-agent`. Responses history
must preserve assistant phases and opaque reasoning items locally for tool
continuation; bind replay to the originating protocol, endpoint and model.
Preserve Anthropic thinking blocks and signatures unmodified during tool turns.
Bind their replay to the preceding system/tools/message prefix; omit incompatible
thinking after local context changes while retaining ordinary text and tool history.

The direct OpenAI-compatible provider path must wait for `run_shell_command`
results to complete before returning a tool result. Do not send
`LongRunningCommandSnapshot` results to OpenAI-compatible providers unless that
same path also exposes the matching long-running command polling/control tools.

Example settings shape:

```toml
[[agents.custom_providers]]
name = "local-openai-compatible"
base_url = "http://localhost:1234/v1"
models = ["qwen3-coder", "llama-local"]
api_type = "open_ai_compatible"
prompt_caching = true
api_key_env_var = "LOCAL_OPENAI_API_KEY"
```

Never store real API keys in the repo, chat, logs, tests, or docs.

## Model List

File: `app/src/ai/llms.rs`

Build the model list from `AISettings.custom_providers` and the local
`AISettings.codex_models` catalog. Never query the Warp server for model metadata.

Local agent command availability requires a configured custom-provider chat
model or a connected Codex model. Ignore fallback models. Neither an API key
nor a localhost endpoint is required. Recompute availability when either
catalog changes, and use the same condition for terminal hints and their actions.

## Agent Harnesses

**Sign in with Codex** adds `codex/<model>` to the built-in Warp agent selector.
Use the installed Codex app-server over stdio for authentication, discovery
and inference. Keep credentials with Codex. Warp owns the conversation,
tool permissions and execution. Do not start a terminal tab or CLI session
when connecting or selecting a model. Keep the explicit CLI harness separate.
Import other harnesses only after review. Never copy credentials, execute config
values, or bind an imported endpoint to an existing secure key.

Relevant files:

- `app/src/ai/agent/api/direct_openai/codex.rs`
- `app/src/ai/agent_sdk/driver/harness/codex.rs`

Local third-party CLI harnesses should run through the local terminal harness
only. They must not create external conversations, upload block snapshots, or
depend on Warp hosted `/harness_support` APIs. Save/resume behavior should be
local, or a no-op until local persistence exists.

Pi runs through an installed `pi-acp` adapter and its own local configuration.
Do not download adapters automatically or add Factory/managed-secret setup.
ACP adapters use a private host-local bridge and native local history. Do not
execute their reported tool calls again in the native executor. Unknown or
uncheckable permissions must be denied; approved requests use at most AllowOnce.
Restored ACP history without a live local channel must reject follow-up prompts,
not fall back to a different provider. PTY transcript resume is not ACP resume.

Child-agent labels are local string metadata. Preserve them through confirmation,
dispatch and local persistence; never inject them into the process environment.
Local native-agent shell recovery may replace an app-owned terminal shell, but
must fail interrupted work and discard queued command bytes rather than replay
commands. External CLI prompts retain their existing user-owned lifecycle.

An unattended local CLI `agent_needs_input` event should end the driver with a
blocked result and retain local resumption state. Never type `/exit` or a
confirmation into that open prompt, or force-kill the user-owned CLI. Desktop
sessions leave this event to the user; permission and question events retain
their existing behavior.

## Usage, Paywall, And Entitlements

Relevant files:

- `app/src/workspaces/user_workspaces.rs`
- `app/src/ai/request_usage_model.rs`
- `app/src/settings_view/ai_page.rs`
- `app/src/settings_view/billing_and_usage_page.rs`
- `app/src/workspace/view.rs`
- `app/src/search/command_search/view.rs`

Policy:

- unlock local/non-cloud AI UX gates;
- hide or no-op cloud/server-only features;
- avoid global paid-plan spoofing that brings billing UI back;
- keep local provider and MCP workflows usable.

## Privacy And Local Diagnostics

Relevant files:

- `app/src/settings/privacy.rs`
- `app/src/settings_view/privacy_page.rs`
- `app/src/lib.rs`

Policy:

- manufacturer/product data collection is not acceptable in this fork;
- event collection code, collectors, persistence, uploads, settings, UI, and
  imports should be removed when encountered rather than merely hidden;
- remote incident upload code and placeholders are removed when encountered;
- cloud conversation storage is disabled;
- server privacy fetch/update code for these removed surfaces should not be
  kept as placeholders;
- setters for cloud conversation storage force `false`;
- app startup should not register manufacturer event collectors or remote
  incident uploaders.

## Startup And Auth

Relevant files:

- `app/src/root_view.rs`
- `app/src/auth/*`
- `app/src/auth/auth_manager/*`

Startup should go directly to the terminal workspace. Auth state should be local
and deterministic. Login, logout, browser auth, device auth, anonymous-user
creation, persisted hosted credentials, and custom-token flows should be no-op
or unreachable from visible UI.

## Upstream Sync

When upstream integration changes this fork, carry delivery through verification,
commit, push to `fork/master`, release bundle build and installation into
`/Applications/WarpOss.app`. Do not end at intake, a plan, or uncommitted edits.
Stop only for a concrete blocker or a user-requested stop. A verified no-op
does not require a rebuild, reinstall or restart.

At the start of each repo work session, check whether `origin/master` has new
commits compared with local `master` before feature work or fixes:

```sh
git status --short --branch
git fetch origin master
git fetch fork master
git log --oneline master..origin/master
```

If upstream has new commits and the worktree is clean or the active changes are
already saved, merge upstream before starting new feature work:

```sh
ts=$(date +%Y%m%d-%H%M%S)
git branch backup/pre-upstream-merge-$ts
git merge --no-ff origin/master -m "Merge upstream master into local-first fork"
```

If the worktree contains substantial user or agent changes, do not mix an
upstream merge into the same edit without an explicit decision. Report the
pending upstream commits and continue only when doing so will not risk the
current work.

Conflict policy:

1. Prefer upstream names, renames, fields, modules, and API terminology when
   upstream changed them.
2. Preserve this fork's local-first behavior.
3. Do not restore login, account, billing, manufacturer data collection,
   remote incident upload, Firebase anonymous user, Warp cloud, Warp Drive, or
   hosted server auth flows.
4. Do not disable MCP wholesale.
5. Do not disable local custom providers or BYOK/custom-provider key config.
6. Do not route custom providers through Warp protobuf/cloud endpoints.

When upstream adds features, classify whether they depend on Warp's proprietary
backend. Hide or no-op clearly cloud-backed features. Preserve or localize
features that can reasonably run through local inference, local storage, local
tools, MCP, or BYOK/custom providers.

For every apparently hosted upstream feature, perform a localization assessment
during the same merge iteration before rejecting it. Separate the user-visible
result from its transport and server implementation, trace its callers and
consumers, and check whether the result can be reproduced with direct
OpenAI-compatible providers, local models, local storage, MCP/local tools,
terminal/client state, or OS APIs. When that adaptation is bounded and does not
need a forbidden third party, implement it unconditionally in the fork with
focused regression coverage during the same iteration. Reject a feature only
after recording concrete evidence that it has no independent local consumer or
cannot work without a prohibited hosted dependency.

After every upstream merge, inspect the incoming commits for new cloud-backed,
hosted, account, billing, manufacturer data collection, remote incident upload,
Warp Drive, or proprietary auth behavior before continuing feature work. Keep
features only when they are already local-first or can be adapted to local
inference, local storage, local tools, MCP, or BYOK/custom providers. Remove,
hide, or no-op features that require proprietary Warp services and cannot be
made local-first.

## Verification Commands

Accepted file diffs must persist their requested operation, including empty
deletions and moves. Destructive operations preserve the requested directory
entry instead of resolving symlinks. Reject hard-link aliases before writing.
Undo marks an action reverted only after persistence succeeds and remains
retryable after failure. Keep ordinary canonicalized open/save behavior.

Run commands from the repository root.

Minimal useful check:

```sh
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"
cargo fmt --check
cargo build --all-targets
cargo build --features local_only --all-targets
```

Focused local-first checks:

```sh
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"
cargo fmt --check
cargo test -p warp --features local_only custom_provider -- --nocapture
cargo test -p warp --features local_only direct_openai -- --nocapture
cargo test -p warp --features local_only defaults_to_true -- --nocapture
cargo test -p warp --features local_only local_first_account_section_is_user_and_cloud_sections_are_hidden -- --nocapture
cargo build --all-targets
cargo build --features local_only --all-targets
TERM=xterm-256color NO_COLOR=1 CLICOLOR=0 ./script/run --features local_only --dont-open
```

Warnings from disabled hosted auth/cloud paths may appear while those upstream
modules still exist. Treat build failures as blockers; evaluate warnings case
by case and remove them when deleting the underlying hosted code is safe.

For native shell completion changes, also run the focused real-shell suite:

```sh
WARP_SHELL_PATH=/bin/zsh CARGO_INCREMENTAL=0 cargo test -p integration \
  --features native_shell_completions_suite --test native_shell_completions \
  -- --test-threads=1
```

This Cargo feature selects only integration-test modules and registrations; it
does not change application behavior. The suite reuses the regular test runner,
hermetic home directory, app startup and PTY path. Do not restore hosted fixtures
to compile unrelated legacy integration suites, or claim this focused suite
verifies those suites.

## macOS Bundle

Use the verified `cargo-bundle` 0.11.0 revision below. Version 0.5.1 can ignore
`CARGO_TARGET_DIR` while packaging and silently copy a stale executable from
the default target. For an incompatible installed tool, use a temporary
`cargo install --root` location and prepend its `bin` directory to PATH; do not
replace a global tool incidentally. Check `cargo bundle --help` after selecting
the tool. Use `--format osx` to avoid an unrequested DMG build.

If `cargo-bundle` is missing:

```sh
cargo install cargo-bundle \
  --git=https://github.com/burtonageo/cargo-bundle \
  --rev 739f92c37c789b5511a448a389cbc76fcebd99df --locked
```

Build the bundle:

```sh
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"
TERM=xterm-256color NO_COLOR=1 CLICOLOR=0 ./script/run --features local_only --dont-open --format osx
```

The `TERM`, `NO_COLOR`, and `CLICOLOR` environment variables avoid an older
`cargo-bundle` failure:

```text
Error(Term(ColorOutOfRange))
```

Bundle path:

```text
target/debug/bundle/osx/WarpOss.app
```

When building in an isolated target, verify that its compiled executable and
the packaged executable have the same Mach-O UUID before removing intermediates.
Codesigning or rpath changes can alter byte hashes without changing that UUID.
Verify the final source/installed byte hashes and signatures separately.

When explicitly requesting common-skill installation with `script/run` or
`script/bootstrap`, set `WARP_SKIP_COMMON_SKILLS_INSTALL=1` to skip that
optional install/update step.

Launch:

```sh
open target/debug/bundle/osx/WarpOss.app
```

Launch with logs:

```sh
target/debug/bundle/osx/WarpOss.app/Contents/MacOS/warp-oss
```

Simple binary:

```text
target/debug/warp-oss
```

## Mandatory End-of-Work Cleanup

Clean up after every work iteration, regardless of success, failure, blocker,
no-op result, or requested stop. Cleanup is a required finalization step, not
conditional on a successful build, push, or production install. Use a
finally-style finalizer for long jobs so ordinary errors do not skip cleanup.

Track temporary files, directories and processes created by the work. Use a
dedicated `mktemp -d` directory for temporary scripts, downloads and logs.
Before deleting it, retain only a concise diagnostic summary and any evidence
needed to resume incomplete work in a durable report or automation memory.
Do not retain full temporary logs by default.

Stop only agent-owned temporary processes before removing their artifacts.
Check for active builds and open files. Do not kill user-owned processes or
delete outputs used by another task. Validate exact paths and reject symlink
targets. Never sweep shared temporary directories, the workspace root, user
data, Git changes, source files, credentials or unrelated caches.

Remove agent-owned temporary files, intermediate builds and Cargo debug
outputs, including temporary debug bundles. Keep an existing or newly requested
debug app only when it is an explicit deliverable or needed by an active user
session. Otherwise remove it and report that the debug launch command is no
longer available. Never delete `target/release/bundle/osx/WarpOss.app` or the
installed `/Applications/WarpOss.app` as cleanup. Avoid full `cargo clean`.

Verify that each cleanup target is absent and protected deliverables remain.
Report what was removed, measured disk space, and any retained paths with the
reason. If cleanup is blocked by an active owner or tool restriction, report
the exact blocker; do not claim cleanup passed or bypass the restriction.

### Cargo Verification Batches

Avoid full `cargo clean` when the current `.app` bundle should be preserved.
After every agent-owned verification batch that runs Cargo tests, checks,
builds, or bundle builds, clean reproducible Cargo cache and debug-output
leftovers before ending the batch. A sequence of immediately adjacent commands
for the same verification gate counts as one batch; clean once after its final
command, not between commands. Do not leave cleanup for a later task or turn.
This repo's debug artifacts can grow by hundreds of gigabytes because
`incremental`, hashed `deps` outputs, and top-level debug binaries keep multiple
feature-set generations side by side.

The following reproducible outputs are cleanup candidates after successful or
failed builds. Resolve their exact paths and ownership before removal. Use
non-forced removal when tool policy rejects forced deletion:

```sh
rm -rf target/debug/incremental \
  target/debug/deps \
  target/debug/build \
  target/debug/examples \
  target/debug/.fingerprint
rm -f target/debug/libwarp*.rlib \
  target/debug/warp \
  target/debug/warp-oss \
  target/debug/stable \
  target/debug/dev 2>/dev/null || true
```

This cleanup removes the simple top-level `target/debug/warp-oss` binary. That
binary is reproducible. Preserve and verify a debug `.app` bundle only under
the explicit-deliverable or active-user-session exceptions above.

When preserving a debug bundle, verify it still exists:

```sh
test -d target/debug/bundle/osx/WarpOss.app && echo app-bundle-present
test -x target/debug/bundle/osx/WarpOss.app/Contents/MacOS/warp-oss && echo app-binary-present
du -sh target
df -h .
```

## Secrets And Sensitive Data

Never commit, print, or include in chat:

- API keys;
- tokens;
- passwords;
- credentials;
- connection strings.

If sensitive values appear, replace them with:

```text
[REDACTED]
```

## Hard No List

Do not:

- create or revive a second long-lived branch such as `local-byok`;
- re-enable login;
- re-enable Firebase anonymous user creation;
- re-enable Warp cloud or Warp Drive cloud sync;
- re-enable manufacturer data collection or event upload;
- re-enable remote incident upload;
- re-enable billing, subscription, Stripe, upgrade, quotas, or paywall surfaces;
- re-enable proprietary hosted agent/server auth flows;
- pass custom providers through the Warp protobuf/cloud endpoint;
- add absolute local machine paths to `AGENTS.md`.
