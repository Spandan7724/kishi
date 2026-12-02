//! Settings and the setup card inside the popup: keys, side effects and rendering.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use gpui::{AnyElement, Context, Focusable, Keystroke, Window, div, prelude::*, px};
use kishi_agent::models::{self, ProviderModels};
use kishi_agent::providers::registry::CustomProvider;
use kishi_agent::{Registry, providers::ProviderDef};

use super::Popup;
use crate::agent_bridge::AppState;
use crate::config::Config;
use crate::platform::{self, shortcut::Shortcut};
use crate::ui::input::InputEvent;
use crate::ui::settings::{Action, EndpointDraft, EndpointStep, ProviderInfo, Row, Settings, Stage, looks_like_key, shortcut_label};
use crate::ui::theme::*;

fn provider_infos(reg: &Registry) -> Vec<ProviderInfo> {
    reg.providers().iter().map(|d: &ProviderDef| ProviderInfo::from_def(d, reg.has_credentials(d), reg.key_source(d))).collect()
}

impl Popup {
    fn registry(&self, cx: &Context<Self>) -> Arc<Registry> {
        cx.global::<AppState>().registry.clone()
    }

    /// Switch to settings (or the first-run setup card).
    pub(super) fn open_settings(&mut self, setup: bool, status: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let reg = self.registry(cx);
        let mut s = Settings::new(setup, provider_infos(&reg), models::load_cache(), Config::load());
        s.status = status;
        s.keyring_note = reg.store().note();
        self.settings = Some(s);
        self.sync_input(window, cx);
        self.refresh_models(None, cx);
        self.refresh_autostart(cx);
        cx.notify();
    }

    pub(super) fn leave_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings = None;
        self.recorder = None;
        self.input.update(cx, |i, cx| {
            i.masked = false;
            i.list_mode = false;
            i.clear(cx);
        });
        let placeholder = if self.thread.answered() {
            "Follow up"
        } else if self.quote.is_some() {
            "Ask about this, or ↵ to explain"
        } else {
            "Ask anything"
        };
        self.input.update(cx, |i, cx| i.set_placeholder(placeholder, cx));
        window.focus(&self.input.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    /// Placeholder, masking and arrow behaviour of the input for the current stage.
    fn sync_input(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &self.settings else { return };
        let (placeholder, masked, list, keep) = match &s.stage {
            Stage::List if s.listing() => ("Search models".to_string(), false, true, true),
            Stage::List if s.config.model.is_some() => ("↵ to change, esc when done".to_string(), false, true, false),
            Stage::List => ("↵ to change".to_string(), false, true, false),
            Stage::Menu { .. } | Stage::Busy => (String::new(), false, true, false),
            Stage::KeyEntry { name, .. } => (format!("Paste the {name} API key"), true, false, false),
            Stage::Endpoint { step, .. } => match step {
                EndpointStep::Name => ("Name, e.g. Groq".to_string(), false, false, false),
                EndpointStep::BaseUrl => ("Base URL, e.g. https://api.groq.com/openai/v1".to_string(), false, false, false),
                EndpointStep::Key => ("API key (leave empty for none)".to_string(), true, false, false),
                EndpointStep::ModelId => ("Model id".to_string(), false, false, false),
            },
            Stage::Shortcut => ("esc to cancel".to_string(), false, true, false),
        };
        let filter = s.filter.clone();
        self.input.update(cx, |i, cx| {
            i.masked = masked;
            i.list_mode = list;
            i.set_placeholder(placeholder, cx);
            if keep {
                if i.text() != filter {
                    i.set_text(&filter, cx);
                }
            } else {
                i.clear(cx);
            }
        });
    }

    fn set_stage(&mut self, stage: Stage, window: &mut Window, cx: &mut Context<Self>) {
        crate::debug!("settings stage → {stage:?}");
        if let Some(s) = &mut self.settings {
            // Back from something started on a row: stay on that row.
            let transient = matches!(stage, Stage::Busy | Stage::Shortcut);
            let back = stage == Stage::List && matches!(s.stage, Stage::Busy | Stage::Shortcut);
            s.stage = stage;
            if transient {
                // These stages show no rows; leave the selection for when the list returns.
            } else if !back || s.selected_row().is_none() {
                s.select_first();
            }
        }
        self.sync_input(window, cx);
        cx.notify();
    }

    /// A key highlighted before the popup opened goes straight into the key field.
    fn prefill_key_from_selection(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(key) = self.selection.as_ref().map(|s| s.text.trim()).filter(|t| looks_like_key(t)).map(str::to_string) else {
            return;
        };
        self.input.update(cx, |i, cx| i.set_text(&key, cx));
        self.status(format!("{name} API key · from the selected text"));
    }

    fn status(&mut self, line: impl Into<String>) {
        if let Some(s) = &mut self.settings {
            s.status = Some(line.into());
        }
    }

    fn save_config(&mut self) {
        if let Some(s) = &self.settings
            && let Err(e) = s.config.save()
        {
            crate::debug!("saving config: {e:#}");
        }
    }

    /// Run `work` off the UI thread, then `done` with its result.
    fn background<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let task = cx.background_executor().spawn(async move { work() });
        let window = self.window_handle;
        cx.spawn(async move |this, cx| {
            let result = task.await;
            if let Some(window) = window {
                let _ = window.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |p, cx| {
                        done(p, result, window, cx);
                        cx.notify();
                    });
                });
            }
        })
        .detach();
    }

    fn refresh_models(&mut self, only: Option<String>, cx: &mut Context<Self>) {
        let reg = self.registry(cx);
        let Some(s) = &mut self.settings else { return };
        let ids: Vec<String> = match &only {
            Some(id) => vec![id.clone()],
            None => reg.providers().iter().filter(|d| reg.has_credentials(d)).map(|d| d.id.clone()).collect(),
        };
        s.loading.extend(ids);
        self.background(
            cx,
            move || models::list_all(&reg, only.as_deref()),
            |p, lists: Vec<ProviderModels>, _, cx| {
                let reg = p.registry(cx);
                if let Some(s) = &mut p.settings {
                    for l in lists {
                        s.loading.retain(|x| *x != l.provider);
                        s.lists.retain(|x| x.provider != l.provider);
                        s.lists.push(l);
                    }
                    s.providers = provider_infos(&reg);
                    if s.selected_row().is_none() {
                        s.select_first();
                    }
                }
            },
        );
    }

    fn refresh_autostart(&mut self, cx: &mut Context<Self>) {
        self.background(
            cx,
            || (platform::session().start_at_login(), platform::session().start_at_login_available()),
            |p, (on, target), _, _| {
                if let Some(s) = &mut p.settings {
                    s.autostart_on = on;
                    s.session_target = target;
                }
            },
        );
    }

    pub(super) fn settings_move(&mut self, down: bool, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.settings
            && matches!(s.stage, Stage::List | Stage::Menu { .. })
        {
            s.move_selection(down);
            self.settings_scroll.scroll_to_item(s.selected);
            cx.notify();
        }
    }

    pub(super) fn settings_input(&mut self, ev: InputEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).text().to_string();
        let Some(s) = &mut self.settings else { return };
        match ev {
            InputEvent::Changed if s.stage == Stage::List && s.listing() => {
                if s.filter != text {
                    s.set_filter(&text);
                    self.settings_scroll.scroll_to_item(s.selected);
                }
            }
            InputEvent::Left | InputEvent::Right if s.stage == Stage::List => {
                if s.step_effort(ev == InputEvent::Right) {
                    self.save_config();
                }
            }
            _ => return,
        }
        cx.notify();
    }

    pub(super) fn settings_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &mut self.settings else { return };
        crate::debug!("settings back from {:?}", s.stage);
        s.status = None;
        match s.stage {
            Stage::List if s.setup && s.picking => {
                s.picking = false;
                s.filter.clear();
                s.select_first();
                self.sync_input(window, cx);
            }
            // Setup is done once a model is chosen: Esc leads to the normal popup.
            Stage::List if s.setup && s.config.model.is_some() => self.leave_settings(window, cx),
            Stage::List if s.setup => self.close(window, cx),
            Stage::List => self.leave_settings(window, cx),
            _ => {
                self.recorder = None;
                s.filter.clear();
                self.set_stage(Stage::List, window, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn settings_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).text().trim().to_string();
        let Some(s) = &mut self.settings else { return };
        crate::debug!("settings enter: stage={:?} filter={:?} selected={} rows={:?}", s.stage, s.filter, s.selected, s.rows());
        s.status = None;
        match s.stage.clone() {
            Stage::List | Stage::Menu { .. } => {
                if let Some(row) = s.selected_row() {
                    self.activate(row, window, cx);
                }
            }
            Stage::KeyEntry { provider, name } => {
                if text.is_empty() {
                    return;
                }
                let reg = self.registry(cx);
                self.status(format!("Checking {name}…"));
                self.set_stage(Stage::Busy, window, cx);
                self.background(
                    cx,
                    move || reg.save_key(&provider, &text).map(|_| provider),
                    |p, r, window, cx| match r {
                        Ok(provider) => {
                            p.set_stage(Stage::List, window, cx);
                            if let Some(s) = &mut p.settings {
                                s.status = None;
                            }
                            p.refresh_models(Some(provider), cx);
                        }
                        Err(e) => {
                            p.status(e.0);
                            p.set_stage(Stage::List, window, cx);
                        }
                    },
                );
            }
            Stage::Endpoint { step, mut draft } => self.endpoint_step(step, &mut draft, text, window, cx),
            Stage::Shortcut | Stage::Busy => {}
        }
        cx.notify();
    }

    fn activate(&mut self, row: Row, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &mut self.settings else { return };
        match row {
            Row::Model { provider, id, .. } => {
                s.choose(&provider, &id);
                self.save_config();
                crate::debug!("model chosen: {provider}/{id}");
                // In the setup card, go back to its lines with start at login next.
                if let Some(s) = self.settings.as_mut().filter(|s| s.setup) {
                    s.picking = false;
                    s.filter.clear();
                    s.selected = s.rows().iter().position(|r| *r == Row::StartAtLogin).unwrap_or(0);
                    self.sync_input(window, cx);
                }
            }
            Row::Group { provider, .. } => {
                if let Some(stage) = s.menu_for(&provider) {
                    self.set_stage(stage, window, cx);
                }
            }
            Row::AddKey { provider, name } => {
                self.set_stage(Stage::KeyEntry { provider, name: name.clone() }, window, cx);
                self.prefill_key_from_selection(&name, cx);
            }
            Row::SignIn => self.sign_in(window, cx),
            Row::AddEndpoint => self.set_stage(Stage::Endpoint { step: EndpointStep::Name, draft: EndpointDraft::default() }, window, cx),
            Row::Shortcut => self.record_shortcut(window, cx),
            Row::StartAtLogin => {
                let on = !s.autostart_on;
                s.config.start_at_login = Some(on);
                self.save_config();
                self.background(
                    cx,
                    move || platform::session().set_start_at_login(on).map_err(|e| format!("{e:#}")),
                    |p, r, _, cx| {
                        if let Err(e) = r {
                            p.status(e);
                        }
                        p.refresh_autostart(cx);
                    },
                );
            }
            Row::RemoveAll => self.set_stage(
                Stage::Menu {
                    title: "Remove the shortcut, start at login and the launcher entry? Settings and keys stay.".into(),
                    actions: vec![Action::ConfirmRemoveAll, Action::Back],
                },
                window,
                cx,
            ),
            Row::SetupModel => {
                s.picking = true;
                s.select_first();
                self.sync_input(window, cx);
            }
            Row::Action(a) => self.run_action(a, window, cx),
            Row::Note(_) => {}
        }
    }

    fn run_action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let reg = self.registry(cx);
        match action {
            Action::Back => self.set_stage(Stage::List, window, cx),
            Action::RemoveKey(id) => {
                let _ = reg.delete_key(&id);
                if let Some(s) = &mut self.settings {
                    s.lists.retain(|l| l.provider != id);
                    s.providers = provider_infos(&reg);
                }
                self.set_stage(Stage::List, window, cx);
            }
            Action::SignOut => {
                self.status("Signing out…");
                self.set_stage(Stage::Busy, window, cx);
                let r2 = reg.clone();
                self.background(
                    cx,
                    move || r2.chatgpt().logout(),
                    move |p, r, window, cx| {
                        match r {
                            Ok(Some(note)) => p.status(note),
                            Ok(None) => p.status("Signed out of ChatGPT"),
                            Err(e) => p.status(e.0),
                        }
                        let infos = provider_infos(&p.registry(cx));
                        if let Some(s) = &mut p.settings {
                            s.lists.retain(|l| l.provider != "chatgpt");
                            s.providers = infos;
                        }
                        p.set_stage(Stage::List, window, cx);
                    },
                );
            }
            Action::EditCustom(id) => {
                let Some(c) = reg.custom_providers().into_iter().find(|c| c.id == id) else { return };
                let draft = EndpointDraft { id: Some(c.id), name: c.name.clone(), base_url: c.base_url, key: String::new() };
                self.set_stage(Stage::Endpoint { step: EndpointStep::Name, draft }, window, cx);
                self.input.update(cx, |i, cx| i.set_text(&c.name, cx));
            }
            Action::RemoveCustom(id) => {
                let _ = reg.remove_custom(&id);
                if let Some(s) = &mut self.settings {
                    s.config.providers = reg.custom_providers();
                    s.lists.retain(|l| l.provider != id);
                    s.providers = provider_infos(&reg);
                    s.forget_model_of(&id);
                }
                self.save_config();
                self.set_stage(Stage::List, window, cx);
            }
            Action::ConfirmRemoveAll => {
                self.status("Removing…");
                self.set_stage(Stage::Busy, window, cx);
                self.background(
                    cx,
                    || platform::uninstall().map_err(|e| format!("{e:#}")),
                    |p, r, window, cx| match r {
                        Ok(_) => {
                            p.close(window, cx);
                            cx.defer(|cx| cx.quit());
                        }
                        Err(e) => {
                            p.status(e);
                            p.set_stage(Stage::List, window, cx);
                        }
                    },
                );
            }
        }
    }

    fn endpoint_step(&mut self, step: EndpointStep, draft: &mut EndpointDraft, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let next = |stage: Stage, prefill: String, p: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            p.set_stage(stage, window, cx);
            if !prefill.is_empty() {
                p.input.update(cx, |i, cx| i.set_text(&prefill, cx));
            }
        };
        match step {
            EndpointStep::Name => {
                if text.is_empty() {
                    return;
                }
                draft.name = text;
                let prefill = draft.base_url.clone();
                next(Stage::Endpoint { step: EndpointStep::BaseUrl, draft: draft.clone() }, prefill, self, window, cx);
            }
            EndpointStep::BaseUrl => {
                if !(text.starts_with("http://") || text.starts_with("https://")) {
                    self.status("The base URL must start with http:// or https://");
                    return;
                }
                draft.base_url = text.trim_end_matches('/').to_string();
                next(Stage::Endpoint { step: EndpointStep::Key, draft: draft.clone() }, String::new(), self, window, cx);
            }
            EndpointStep::Key => {
                draft.key = text;
                let reg = self.registry(cx);
                let id = draft.id.clone().unwrap_or_else(|| reg.new_custom_id(&draft.name));
                let existing = reg.custom_providers().into_iter().find(|c| c.id == id);
                let custom = CustomProvider {
                    id: id.clone(),
                    name: draft.name.clone(),
                    format: "openai-chat".into(),
                    base_url: draft.base_url.clone(),
                    api_key_cmd: existing.as_ref().and_then(|c| c.api_key_cmd.clone()),
                    models: existing.map(|c| c.models).unwrap_or_default(),
                };
                if let Err(e) = reg.set_custom(custom) {
                    self.status(e.0);
                    return;
                }
                if !draft.key.is_empty() {
                    let _ = reg.save_key(&id, &draft.key);
                }
                if let Some(s) = &mut self.settings {
                    s.config.providers = reg.custom_providers();
                    s.providers = provider_infos(&reg);
                }
                self.save_config();
                let name = draft.name.clone();
                let draft = draft.clone();
                self.status(format!("Checking {name}…"));
                self.set_stage(Stage::Busy, window, cx);
                self.background(
                    cx,
                    move || {
                        let def = reg.get(&id).expect("just added");
                        models::list_provider(&reg, &def)
                    },
                    move |p, list: ProviderModels, window, cx| {
                        let ok = list.error.is_none() && !list.models.is_empty();
                        crate::debug!("endpoint {}: {} models, error {:?}", list.provider, list.models.len(), list.error);
                        let line = match &list.error {
                            None => format!("{}: {} models", list.name, list.models.len()),
                            Some(e) => format!("{e}. Type a model id to use instead."),
                        };
                        if let Some(s) = &mut p.settings {
                            s.lists.retain(|l| l.provider != list.provider);
                            if ok {
                                s.lists.push(list.clone());
                            }
                        }
                        let mut cache = models::load_cache();
                        cache.retain(|l| l.provider != list.provider);
                        if ok {
                            cache.push(list);
                            models::save_cache(&cache);
                            p.set_stage(Stage::List, window, cx);
                        } else {
                            p.set_stage(
                                Stage::Endpoint {
                                    step: EndpointStep::ModelId,
                                    draft: EndpointDraft { id: Some(draft.id.clone().unwrap_or_default()), ..draft.clone() },
                                },
                                window,
                                cx,
                            );
                        }
                        p.status(line);
                    },
                );
            }
            EndpointStep::ModelId => {
                if text.is_empty() {
                    return;
                }
                let reg = self.registry(cx);
                let name = draft.name.clone();
                let Some(mut c) = reg.custom_providers().into_iter().find(|c| c.name == name) else { return };
                if !c.models.contains(&text) {
                    c.models.push(text.clone());
                }
                let id = c.id.clone();
                let _ = reg.set_custom(c);
                if let Some(s) = &mut self.settings {
                    s.config.providers = reg.custom_providers();
                    s.lists.retain(|l| l.provider != id);
                }
                self.save_config();
                self.set_stage(Stage::List, window, cx);
                self.refresh_models(Some(id), cx);
            }
        }
    }

    /// The browser sign-in can't happen while the popup holds the keyboard, so the popup
    /// closes, the sign-in continues in the background, and settings reopens with the
    /// result.
    fn sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reg = self.registry(cx);
        let capture = self.capture.clone();
        self.status("Continue in the browser…");
        self.set_stage(Stage::Busy, window, cx);
        let (tx, rx) = futures::channel::oneshot::channel();
        std::thread::spawn(move || {
            let r = reg.chatgpt().login(&|url| crate::cli::open_url(url), &|line| crate::debug!("sign-in: {line}"), &AtomicBool::new(false));
            if r.is_ok() {
                let def = reg.get("chatgpt").expect("built-in");
                let list = models::list_provider(&reg, &def);
                let mut cache = models::load_cache();
                cache.retain(|l| l.provider != "chatgpt");
                cache.push(list);
                models::save_cache(&cache);
            }
            let _ = tx.send(r);
        });
        cx.spawn(async move |_, cx| {
            let result = rx.await;
            let line = match result {
                Ok(Ok(a)) => format!("Signed in to ChatGPT{}", a.email.map(|e| format!(" as {e}")).unwrap_or_default()),
                Ok(Err(e)) => e.0,
                Err(_) => "Sign-in stopped".into(),
            };
            cx.update(|cx| {
                if let Some(h) = cx.global::<AppState>().popup {
                    super::close(cx, h);
                }
                super::open_with(cx, capture, None, Some(line));
            });
        })
        .detach();
        let handle = self.window_handle;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(900)).await;
            if let Some(h) = handle {
                let _ = h.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |p, cx| p.close(window, cx));
                });
            }
        })
        .detach();
    }

    /// Record the next key combination as the new shortcut.
    fn record_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_stage(Stage::Shortcut, window, cx);
        self.status("Press the new shortcut");
        let weak = cx.entity().downgrade();
        self.recorder = Some(cx.intercept_keystrokes(move |ev, window, cx| {
            let ks = ev.keystroke.clone();
            if let Some(e) = weak.upgrade() {
                e.update(cx, |p, cx| p.recorded(ks, window, cx));
                cx.stop_propagation();
            }
        }));
    }

    fn recorded(&mut self, ks: Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.as_ref().is_none_or(|s| s.stage != Stage::Shortcut) {
            return;
        }
        if ks.key == "escape" {
            self.recorder = None;
            if let Some(s) = &mut self.settings {
                s.status = None;
            }
            return self.set_stage(Stage::List, window, cx);
        }
        let Some(recorded) = Shortcut::from_keystroke(&ks) else { return };
        if !recorded.is_usable() {
            self.status("Use at least one of ctrl, alt, super or shift");
            return cx.notify();
        }
        let shortcut = recorded.text();
        self.recorder = None;
        self.status(format!("Applying {}…", shortcut_label(&shortcut)));
        self.set_stage(Stage::Busy, window, cx);
        let s2 = shortcut.clone();
        self.background(
            cx,
            move || platform::desktop().apply_shortcut(&s2).map_err(|e| format!("{e:#}")),
            move |p, r, window, cx| {
                match r {
                    Ok(()) => {
                        if let Some(s) = &mut p.settings {
                            s.config.shortcut = Some(shortcut.clone());
                            s.status = None;
                        }
                        p.save_config();
                        crate::debug!("shortcut set to {shortcut}");
                    }
                    Err(e) => p.status(e),
                }
                p.set_stage(Stage::List, window, cx);
            },
        );
    }

    pub(super) fn render_settings(&self) -> AnyElement {
        let Some(s) = &self.settings else { return div().into_any_element() };
        let rows = s.rows();
        let current = s.config.model.clone().unwrap_or_default();
        let title = match &s.stage {
            Stage::Menu { title, .. } => Some(title.clone()),
            Stage::KeyEntry { name, .. } => Some(format!("{name} API key")),
            Stage::Endpoint { draft, .. } => Some(match &draft.id {
                Some(_) => format!("Edit {}", draft.name),
                None => "Add OpenAI-compatible endpoint".into(),
            }),
            _ => None,
        };
        let status = s.status.clone().or(title).or_else(|| s.keyring_note.clone().filter(|_| matches!(s.stage, Stage::KeyEntry { .. })));
        let line = |left: String, right: String, selected: bool, bright: bool| {
            div()
                .flex()
                .justify_between()
                .gap(px(12.))
                .mx(px(6.))
                .px(px(10.))
                .py(px(2.))
                .rounded(px(6.))
                .when(selected, |d| d.bg(row_active()))
                .text_color(if selected || bright { text_1() } else { text_2() })
                .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().child(left))
                // Kept whole up to a cap: the setup card's model line shows a full model id here.
                .child(
                    div()
                        .flex_none()
                        .max_w(px(220.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(12.))
                        .text_color(text_3())
                        .child(right),
                )
        };
        let children = rows.iter().enumerate().map(|(i, row)| {
            let sel = i == s.selected && row.selectable();
            match row {
                Row::Group { name, right, .. } => div()
                    .mt(px(if i == 0 { 2. } else { 8. }))
                    .child(
                        line(name.clone(), if sel { right.clone() } else { String::new() }, sel, false)
                            .text_size(px(12.))
                            .when(!sel, |d| d.text_color(text_3())),
                    )
                    .into_any_element(),
                Row::Model { provider, id, label } => {
                    let is_current = format!("{provider}/{id}") == current;
                    let right = if is_current {
                        if sel && s.effort_choices().len() > 1 { format!("← {} →", s.effort()) } else { s.effort() }
                    } else {
                        String::new()
                    };
                    line(label.clone(), right, sel, is_current).into_any_element()
                }
                Row::Note(t) => div().px(px(16.)).py(px(2.)).text_size(px(SMALL_SIZE)).text_color(text_3()).child(t.clone()).into_any_element(),
                Row::AddKey { name, .. } => line(format!("{name} · add key"), String::new(), sel, false).into_any_element(),
                Row::SignIn => line("ChatGPT plan · sign in".into(), String::new(), sel, false).into_any_element(),
                Row::AddEndpoint => line("Add OpenAI-compatible endpoint".into(), String::new(), sel, false).mt(px(6.)).into_any_element(),
                Row::Shortcut => line("Shortcut".into(), shortcut_label(s.config.shortcut()), sel, false).into_any_element(),
                Row::StartAtLogin => {
                    let right = if !s.session_target {
                        "unavailable".into()
                    } else if s.autostart_on {
                        "on".into()
                    } else {
                        "off".into()
                    };
                    line("Start at login".into(), right, sel, false).into_any_element()
                }
                Row::RemoveAll => line("Remove from this computer".into(), String::new(), sel, false).into_any_element(),
                Row::SetupModel => {
                    let right = if current.is_empty() { "choose".to_string() } else { current.clone() };
                    line("Model".into(), right, sel, false).into_any_element()
                }
                Row::Action(a) => line(a.label(&s.providers), String::new(), sel, false).into_any_element(),
            }
        });
        div()
            .flex()
            .flex_col()
            .flex_shrink(1.)
            .min_h(px(0.))
            .pt(px(8.))
            .when_some(status, |d, t| {
                d.child(div().px(px(PAD_X)).pt(px(2.)).pb(px(6.)).text_size(px(SMALL_SIZE)).line_height(px(SMALL_LINE)).text_color(text_2()).child(t))
            })
            .child(
                div()
                    .id("settings")
                    .flex()
                    .flex_col()
                    .flex_shrink(1.)
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .track_scroll(&self.settings_scroll)
                    .pb(px(4.))
                    .children(children),
            )
            .into_any_element()
    }
}
