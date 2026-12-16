mod codex;
mod import;

use super::*;
use crate::tab_configs::session_config::{SessionType, build_tab_config};
use crate::workspace::WorkspaceAction;
use warpui::platform::{Cursor, FilePickerConfiguration};
use warpui::ui_components::button::ButtonVariant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    Connect,
    CancelLogin,
    Verify,
    Launch(usize),
    Scan,
    Toggle(usize, usize),
    ToggleGroup(usize),
    Import,
    Close,
}

#[derive(Default)]
enum Codex {
    #[default]
    Idle,
    Waiting {
        _cancel: async_channel::Sender<()>,
        code: Option<String>,
    },
    Ready(codex::Catalog),
    Failed(&'static str),
}

#[derive(Default)]
enum Wizard {
    #[default]
    Closed,
    Scanning,
    Review(import::Preview),
    Saved(usize),
}

#[derive(Default)]
pub(super) struct State {
    codex: Codex,
    wizard: Wizard,
    login_generation: u64,
    scan_generation: u64,
    import_error: Option<&'static str>,
    buttons: RefCell<HashMap<Action, MouseStateHandle>>,
}

impl AISettingsPageView {
    pub(super) fn handle_connection(&mut self, action: Action, ctx: &mut ViewContext<Self>) {
        let state = &mut self.connections;
        match action {
            Action::Connect => {
                if matches!(state.codex, Codex::Waiting { .. }) {
                    return;
                }
                state.login_generation += 1;
                let generation = state.login_generation;
                let (cancel, canceled) = async_channel::bounded(1);
                let (codes, rx) = async_channel::bounded(2);
                state.codex = Codex::Waiting {
                    _cancel: cancel,
                    code: None,
                };
                let _ = ctx.spawn_stream_local(
                    rx,
                    move |me, value, ctx| {
                        if me.connections.login_generation == generation
                            && let Codex::Waiting { code, .. } = &mut me.connections.codex
                        {
                            *code = value;
                            ctx.notify();
                        }
                    },
                    |_, _| {},
                );
                ctx.spawn(codex::connect(codes, canceled), move |me, result, ctx| {
                    if me.connections.login_generation == generation {
                        me.connections.codex = match result {
                            Ok(catalog) => Codex::Ready(catalog),
                            Err(message) => Codex::Failed(message),
                        };
                        ctx.notify();
                    }
                });
            }
            Action::CancelLogin => state.cancel_login(),
            Action::Verify => {
                if matches!(state.codex, Codex::Waiting { code: Some(_), .. }) {
                    ctx.open_url(codex::DEVICE_URL);
                }
            }
            Action::Launch(index) => {
                let Codex::Ready(catalog) = &state.codex else {
                    return;
                };
                let Some(command) = catalog.command(index) else {
                    return;
                };
                ctx.open_file_picker(
                    move |result, ctx| {
                        let Some(path) = result.ok().and_then(|paths| paths.into_iter().next())
                        else {
                            return;
                        };
                        let mut tab = build_tab_config(
                            &SessionType::CliAgent(CLIAgent::Codex),
                            std::path::Path::new(&path),
                            false,
                            false,
                        );
                        tab.panes[0].commands = Some(vec![command]);
                        ctx.dispatch_typed_action_deferred(WorkspaceAction::SelectTabConfig(tab));
                    },
                    FilePickerConfiguration::new().folders_only(),
                );
            }
            Action::Scan => {
                state.scan_generation += 1;
                let generation = state.scan_generation;
                state.wizard = Wizard::Scanning;
                state.import_error = None;
                ctx.spawn(
                    async { import::Preview::scan() },
                    move |me, mut preview, ctx| {
                        if me.connections.scan_generation != generation {
                            return;
                        }
                        let keys = ApiKeyManager::as_ref(ctx);
                        if keys.keys_ready() {
                            preview.prepare(
                                &AISettings::as_ref(ctx).custom_providers,
                                &keys.keys().custom,
                            );
                            me.connections.wizard = Wizard::Review(preview);
                        } else {
                            me.connections.wizard = Wizard::Closed;
                            me.connections.import_error =
                                Some("Wait for secure storage to load. Then scan again.");
                        }
                        ctx.notify();
                    },
                );
            }
            Action::Toggle(group, model) => {
                if let Wizard::Review(preview) = &mut state.wizard
                    && let Some(candidate) = preview.candidates.get_mut(group)
                    && model < candidate.config.models.len()
                    && !candidate.selected.remove(&model)
                {
                    candidate.selected.insert(model);
                }
            }
            Action::ToggleGroup(group) => {
                if let Wizard::Review(preview) = &mut state.wizard
                    && let Some(candidate) = preview.candidates.get_mut(group)
                {
                    if candidate.selected.len() == candidate.config.models.len() {
                        candidate.selected.clear();
                    } else {
                        candidate.selected.extend(0..candidate.config.models.len());
                    }
                }
            }
            Action::Close => state.close_wizard(),
            Action::Import => {
                let Wizard::Review(preview) = &state.wizard else {
                    return;
                };
                let keys = ApiKeyManager::as_ref(ctx);
                let live = &AISettings::as_ref(ctx).custom_providers;
                let result = if !custom_provider_editor_actions_allowed(
                    keys.keys_ready(),
                    custom_provider_ids_are_persisted(live),
                ) {
                    Err("Provider settings are not ready. Retry after loading.")
                } else if self.provider_editor_error_state.global_message().is_some()
                    || !self
                        .provider_editor_error_state
                        .messages
                        .borrow()
                        .is_empty()
                {
                    Err("Resolve provider edits before importing.")
                } else {
                    preview.selection(live, &keys.keys().custom)
                };
                match result {
                    Err(message) => state.import_error = Some(message),
                    Ok(configs) => {
                        let added = configs.len() - live.len();
                        if persist_custom_provider_configs(configs, ctx).is_err() {
                            state.import_error =
                                Some("Cannot save providers. Check settings and retry.");
                        } else {
                            state.import_error = None;
                            state.wizard = Wizard::Saved(added);
                            self.page = Self::build_page(
                                self.active_subpage,
                                self.provider_editor_error_state.clone(),
                                ctx,
                            );
                        }
                    }
                }
            }
        }
        ctx.notify();
    }
}

impl State {
    fn cancel_login(&mut self) {
        self.login_generation += 1;
        // Dropping the last sender also cancels the child when the view is disposed.
        self.codex = Codex::Idle;
    }

    fn close_wizard(&mut self) {
        self.scan_generation += 1;
        self.wizard = Wizard::Closed;
        self.import_error = None;
    }

    pub(super) fn close_pending(&mut self) {
        if matches!(self.codex, Codex::Waiting { .. }) {
            self.cancel_login();
        }
        self.close_wizard();
    }

    pub(super) fn render(&self, appearance: &Appearance, app: &AppContext) -> Box<dyn Element> {
        let button = |label: &str, action: Action, accent: bool| {
            let mouse = self.buttons.borrow_mut().entry(action).or_default().clone();
            let variant = if accent {
                ButtonVariant::Accent
            } else {
                ButtonVariant::Secondary
            };
            appearance
                .ui_builder()
                .button(variant, mouse)
                .with_text_label(label.to_owned())
                .build()
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action(AISettingsPageAction::Connection(action))
                })
                .finish()
        };
        let description = |text: String| render_ai_setting_description(text, true, app);
        let mut content = Flex::column().with_spacing(12.);
        let mut actions = Wrap::row().with_spacing(8.).with_run_spacing(8.);
        let waiting = matches!(self.codex, Codex::Waiting { .. });
        if waiting {
            if let Codex::Waiting {
                code: Some(code), ..
            } = &self.codex
            {
                content.add_child(description(format!(
                    "Enter {code} at {}. Keep the code private.",
                    codex::DEVICE_URL
                )));
                actions.add_child(button("Open OpenAI device page", Action::Verify, true));
            } else {
                content.add_child(description("Connecting to Codex…".to_owned()));
            }
            actions.add_child(button("Cancel sign-in", Action::CancelLogin, false));
        } else {
            let label = if matches!(self.codex, Codex::Ready(_)) {
                "Refresh Codex models"
            } else {
                "Sign in with Codex"
            };
            actions.add_child(button(label, Action::Connect, false));
        }
        if !matches!(self.wizard, Wizard::Scanning) {
            let label = if matches!(self.wizard, Wizard::Review(_)) {
                "Scan again"
            } else {
                "Import models…"
            };
            actions.add_child(button(label, Action::Scan, false));
        }
        content.add_child(actions.finish());
        match &self.codex {
            Codex::Failed(error) => content.add_child(description((*error).to_owned())),
            Codex::Ready(catalog) => {
                content.add_child(description("Select a Codex model, then choose a folder for a new terminal tab.".to_owned()));
                let mut models = Wrap::row().with_spacing(8.).with_run_spacing(8.);
                for (i,id) in catalog.models.iter().enumerate() {
                    models.add_child(button(id,Action::Launch(i),false));
                }
                content.add_child(models.finish());
            }
            Codex::Idle => content.add_child(description("Codex CLI manages ChatGPT sign-in and runs in its own tab. Import reads local Pi, Oh My Pi and OpenCode settings.".to_owned())),
            Codex::Waiting { .. } => {}
        }
        match &self.wizard {
            Wizard::Closed => {}
            Wizard::Scanning => {
                content.add_child(description("Reading local model settings…".to_owned()))
            }
            Wizard::Saved(count) => content.add_child(description(format!(
                "Added {count} connections. Configure credentials below if required."
            ))),
            Wizard::Review(preview) => {
                content.add_child(render_separator(appearance));
                content.add_child(description("Review each destination before import. Only selected models and connection details will be saved. Set keys and environment variables separately.".to_owned()));
                for notice in &preview.notices {
                    content.add_child(description(notice.clone()));
                }
                let mut count = 0;
                for (group, candidate) in preview.candidates.iter().enumerate() {
                    let config = &candidate.config;
                    content.add_child(description(format!(
                        "{} · {} · {}\n{}",
                        candidate.source,
                        config.name,
                        config.api_type.display_name(),
                        config.base_url
                    )));
                    let mut models = Wrap::row().with_spacing(8.).with_run_spacing(8.);
                    let all = candidate.selected.len() == config.models.len();
                    if config.models.len() > 1 {
                        models.add_child(button(
                            if all { "Clear all" } else { "Select all" },
                            Action::ToggleGroup(group),
                            false,
                        ));
                    }
                    for (i, id) in config.models.iter().enumerate() {
                        let selected = candidate.selected.contains(&i);
                        let label = if selected {
                            format!("✓ {id}")
                        } else {
                            id.clone()
                        };
                        models.add_child(button(&label, Action::Toggle(group, i), selected));
                    }
                    count += candidate.selected.len();
                    content.add_child(models.finish());
                }
                let mut controls = Wrap::row().with_spacing(8.).with_run_spacing(8.);
                if count > 0 {
                    controls.add_child(button(
                        &format!("Import selected ({count})"),
                        Action::Import,
                        true,
                    ));
                }
                controls.add_child(button("Cancel", Action::Close, false));
                content.add_child(controls.finish());
            }
        }
        if let Some(error) = self.import_error {
            content.add_child(description(error.to_owned()));
        }
        content.finish()
    }
}
