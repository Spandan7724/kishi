use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
use gpui::layer_shell::*;
use gpui::{
    App, Bounds, BoxShadow, Context, Entity, FocusHandle, Focusable, Font, FontWeight, KeyBinding, ScrollHandle, SharedString, Size, StyledText,
    Subscription, Task, TextRun, Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, actions, canvas, div,
    hsla, point, prelude::*, px,
};
use kishi_agent::{AgentCommand, AgentEvent, AskRequest, ModelRef, ProjectContext, Selection};

use super::input::{InputEvent, TextInput};
use super::markdown::{self, Block, Span};
use super::quote::{Placement, Quote, place};
use super::settings::Settings;
use super::theme::*;
use super::thread::Thread;
use crate::agent_bridge::{self, AppState};
use crate::config::Config;
use crate::ipc::POPUP_OPEN;
use crate::platform::{Capture, WindowInfo};

mod settings_view;
#[cfg(test)]
mod tests;

actions!(kishi_popup, [Submit, ReplaceSelection, Close, OpenSettings, Detach, Up, Down]);

const CONTEXT: &str = "KishiPopup";

pub fn bind_keys(cx: &mut App) {
    let c = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("enter", Submit, c),
        KeyBinding::new("ctrl-enter", ReplaceSelection, c),
        KeyBinding::new("escape", Close, c),
        KeyBinding::new("ctrl-,", OpenSettings, c),
        KeyBinding::new("ctrl-d", Detach, c),
        KeyBinding::new("up", Up, c),
        KeyBinding::new("down", Down, c),
    ]);
}

pub struct Popup {
    focus: FocusHandle,
    input: Entity<TextInput>,
    quote: Option<Quote>,
    selection: Option<Selection>,
    source: Option<WindowInfo>,
    thread: Thread,
    placement: Placement,
    project: Option<ProjectContext>,
    project_detached: bool,
    /// The card as last laid out, to size the surface to it.
    card: Bounds<gpui::Pixels>,
    blink_on: bool,
    scroll: ScrollHandle,
    /// The transparent surface below the popup that turns a click outside into a close.
    catcher: Option<WindowHandle<Catcher>>,
    closed: bool,
    /// Settings or the first-run setup card, when shown instead of the conversation.
    pub(crate) settings: Option<Settings>,
    settings_scroll: ScrollHandle,
    /// Kept to reopen settings at the same place (after the browser sign-in).
    capture: Capture,
    pub(crate) recorder: Option<Subscription>,
    window_handle: Option<gpui::AnyWindowHandle>,
    /// Project detection is still running; an Enter meanwhile waits for it.
    detecting: bool,
    submit_waiting: bool,
    _blink: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl Popup {
    fn new(capture: Capture, placement: Placement, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let kept = Capture { selection: None, project: None, ..capture.clone() };
        let class = capture.window.as_ref().map(|w| w.class.clone()).unwrap_or_default();
        let quote = capture.selection.as_deref().map(|s| Quote::new(s, &class));
        let placeholder = if quote.is_some() { "Ask about this, or ↵ to explain" } else { "Ask anything" };
        let input = cx.new(|cx| TextInput::new(cx, placeholder));
        let selection = capture.selection.as_ref().map(|text| Selection {
            text: text.clone(),
            app_class: class.clone(),
            window_title: capture.window.as_ref().map(|w| w.title.clone()).unwrap_or_default(),
        });
        let session = cx.global_mut::<AppState>().next_session();
        let focus = cx.focus_handle();
        window.focus(&input.read(cx).focus_handle(cx), cx);
        #[allow(unused_mut)]
        let mut subscriptions = vec![cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| this.on_input(*ev, window, cx))];
        // Outside Linux there is no click catcher: clicking elsewhere takes focus away.
        #[cfg(not(target_os = "linux"))]
        subscriptions.push(cx.observe_window_activation(window, |this, window, cx| {
            crate::debug!("popup active: {}", window.is_window_active());
            if !window.is_window_active() {
                this.close(window, cx);
            }
        }));
        let blink = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(530)).await;
                let alive = this.update(cx, |p, cx| {
                    if p.thread.busy() {
                        p.blink_on = !p.blink_on;
                        cx.notify();
                    } else {
                        p.blink_on = true;
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        Self {
            focus,
            input,
            quote,
            selection,
            source: capture.window,
            thread: Thread::new(session),
            placement,
            project: capture.project,
            project_detached: false,
            card: Bounds::default(),
            blink_on: true,
            scroll: ScrollHandle::new(),
            catcher: None,
            closed: false,
            settings: None,
            settings_scroll: ScrollHandle::new(),
            capture: kept,
            recorder: None,
            window_handle: Some(window.window_handle()),
            detecting: false,
            submit_waiting: false,
            _blink: blink,
            _subscriptions: subscriptions,
        }
    }

    fn on_input(&mut self, ev: InputEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.is_some() {
            self.settings_input(ev, window, cx);
        } else if ev == InputEvent::BackspaceEmpty {
            self.drop_quote(cx);
        }
    }

    /// Backspace in the empty input before anything is asked: this popup isn't about the
    /// selected text after all. It isn't offered again until something new is highlighted.
    fn drop_quote(&mut self, cx: &mut Context<Self>) {
        if self.quote.is_none() || self.thread.answered() {
            return;
        }
        self.quote = None;
        self.selection = None;
        crate::platform::selection::used();
        self.input.update(cx, |i, cx| i.set_placeholder("Ask anything", cx));
        crate::debug!("quote dropped");
        cx.notify();
    }

    /// Find the project in the background; the popup is already on screen.
    fn detect_project(&mut self, (window_info, selection): (Option<WindowInfo>, Option<String>), window: &mut Window, cx: &mut Context<Self>) {
        self.detecting = true;
        let roots = Config::load().search_roots();
        let task =
            cx.background_executor().spawn(async move { crate::platform::project::detect(window_info.as_ref(), selection.as_deref(), &roots) });
        cx.spawn_in(window, async move |this, cx| {
            let project = task.await;
            let _ = this.update_in(cx, |p, window, cx| {
                p.detecting = false;
                if p.project.is_none() {
                    p.project = project;
                }
                if std::mem::take(&mut p.submit_waiting) {
                    p.submit(&Submit, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn on_agent_event(&mut self, event: AgentEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.thread.apply(&event) {
            if matches!(event, AgentEvent::Done { .. } | AgentEvent::Error { .. }) {
                self.input.update(cx, |i, cx| i.set_placeholder("Follow up", cx));
            }
            self.blink_on = true;
            self.scroll.scroll_to_bottom();
            cx.notify();
        }
    }

    fn attached_project(&self) -> Option<&ProjectContext> {
        self.project.as_ref().filter(|_| !self.project_detached)
    }

    fn submit(&mut self, _: &Submit, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.is_some() {
            return self.settings_enter(window, cx);
        }
        if self.thread.busy() {
            return;
        }
        if self.detecting {
            self.submit_waiting = true;
            return;
        }
        let question = self.input.read(cx).text().trim().to_string();
        if question.is_empty() && self.selection.is_none() {
            return; // nothing selected and nothing asked
        }
        let config = Config::load();
        let model = config
            .model
            .as_deref()
            .and_then(ModelRef::parse)
            .or_else(|| cx.global::<AppState>().registry.script().map(|_| ModelRef { provider: "scripted".into(), model: "script".into() }));
        self.thread.start(&question);
        self.input.update(cx, |i, cx| i.clear(cx));
        let Some(model) = model else {
            self.thread.exchanges.pop();
            self.open_settings(true, None, window, cx);
            return;
        };
        // A level saved for another model would fail every ask; fall back to the default.
        let effort = config.effort.filter(|e| e != "default").filter(|e| {
            let ok = kishi_agent::models::model_efforts(&kishi_agent::models::load_cache(), &model.provider, &model.model)
                .is_none_or(|levels| levels.contains(e));
            if !ok {
                crate::debug!("effort {e} isn't offered for {model}; sending the default");
            }
            ok
        });
        if self.selection.is_some() {
            crate::platform::selection::used();
        }
        let request = AskRequest { model, effort, selection: self.selection.clone(), project: self.attached_project().cloned(), question };
        crate::debug!("ask sent (session {})", self.thread.session);
        agent_bridge::send(cx, AgentCommand::Ask { session: self.thread.session, request: Box::new(request) });
        self.scroll.scroll_to_bottom();
        cx.notify();
    }

    fn replace(&mut self, _: &ReplaceSelection, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.is_some() {
            return;
        }
        let Some(text) = self.thread.replacement.clone() else { return };
        if self.thread.busy() {
            return;
        }
        let source = self.source.clone();
        self.close(window, cx);
        std::thread::spawn(move || {
            if let Err(e) = crate::platform::desktop().paste_into(source.as_ref(), &text) {
                crate::debug!("replace: {e}");
            }
        });
    }

    fn on_close(&mut self, _: &Close, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.is_some() {
            return self.settings_back(window, cx);
        }
        self.close(window, cx);
    }

    fn on_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.as_ref().is_some_and(|s| !s.setup) {
            self.leave_settings(window, cx);
        } else if self.settings.is_none() {
            self.open_settings(false, None, window, cx);
        }
    }

    fn on_up(&mut self, _: &Up, _window: &mut Window, cx: &mut Context<Self>) {
        self.settings_move(false, cx);
    }

    fn on_down(&mut self, _: &Down, _window: &mut Window, cx: &mut Context<Self>) {
        self.settings_move(true, cx);
    }

    fn detach(&mut self, _: &Detach, _window: &mut Window, cx: &mut Context<Self>) {
        if self.project.is_some() && self.settings.is_none() && !self.thread.answered() {
            self.project_detached = !self.project_detached;
            cx.notify();
        }
    }

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closed {
            return;
        }
        self.closed = true;
        let session = self.thread.session;
        if self.thread.busy() {
            agent_bridge::send(cx, AgentCommand::Abort { session });
        }
        agent_bridge::send(cx, AgentCommand::Close { session });
        let state = cx.global_mut::<AppState>();
        if state.popup.is_some_and(|h| h.window_id() == window.window_handle().window_id()) {
            state.popup = None;
        }
        POPUP_OPEN.store(false, Ordering::SeqCst);
        if let Some(c) = self.catcher.take() {
            let _ = c.update(cx, |_, w, _| w.remove_window());
        }
        window.remove_window();
    }

    /// Size the surface to the card and limit pointer input to the card.
    fn fit(&mut self, card: Bounds<gpui::Pixels>, window: &mut Window) {
        let h = f32::from(card.size.height);
        let grew = (h - f32::from(self.card.size.height)).abs() >= 0.5;
        self.card = card;
        if !grew {
            return;
        }
        crate::debug!("card height {h}");
        // Outside Linux the window can't be moved, so it opens at full height and stays
        // that size; the card sits at its top or bottom.
        // After the frame, not during it: a resize asked for before the compositor's first
        // configure is overwritten by it, and the compositor then squeezes the taller frame
        // into the old size.
        #[cfg(target_os = "linux")]
        window.on_next_frame(move |window, _| window.resize(Size::new(px(CARD_WIDTH + 2. * SHADOW_PAD), px(h + 2. * SHADOW_PAD))));
        window.set_input_region(Some(&[card]));
        #[cfg(windows)]
        clip_to_card(window, card);
    }

    fn render_paragraph(spans: &[Span], cursor: bool, window: &Window) -> StyledText {
        let base = window.text_style().font();
        let mono = Font { family: MONO_FONT.into(), ..base.clone() };
        let bold = Font { weight: FontWeight::MEDIUM, ..base.clone() };
        let italic = Font { style: gpui::FontStyle::Italic, ..base.clone() };
        let mut text = String::new();
        let mut runs = Vec::new();
        let mut push = |s: &str, font: &Font, color: gpui::Rgba, bg: Option<gpui::Rgba>| {
            if s.is_empty() {
                return;
            }
            text.push_str(s);
            runs.push(TextRun {
                len: s.len(),
                font: font.clone(),
                color: color.into(),
                background_color: bg.map(Into::into),
                underline: None,
                strikethrough: None,
            });
        };
        for span in spans {
            match span {
                Span::Text(s) => push(s, &base, text_1(), None),
                Span::Bold(s) => push(s, &bold, gpui::rgba(0xffffffff), None),
                Span::Italic(s) => push(s, &italic, text_1(), None),
                Span::Code(s) => push(&format!("\u{202f}{s}\u{202f}"), &mono, gpui::rgba(0xffffffff), Some(code_inline_bg())),
            }
        }
        if cursor {
            push("\u{2009}", &base, text_1(), None);
            push("\u{2588}", &mono, text_2(), None);
        }
        StyledText::new(SharedString::from(text)).with_runs(runs)
    }

    fn render_answer(&self, answer: &str, streaming: bool, window: &Window) -> Vec<gpui::AnyElement> {
        let mut blocks = markdown::parse(answer);
        let cursor = streaming && self.blink_on;
        let mut out = Vec::new();
        let cursor_on_code = matches!(blocks.last(), Some(Block::Code(_)));
        if streaming && (blocks.is_empty() || cursor_on_code) {
            blocks.push(Block::Paragraph(Vec::new()));
        }
        let n = blocks.len();
        for (i, block) in blocks.iter().enumerate() {
            let last = i + 1 == n;
            match block {
                Block::Paragraph(spans) => out.push(
                    div()
                        .mb(px(if last { 0. } else { 8. }))
                        .child(Self::render_paragraph(spans, last && cursor, window))
                        .when(last && streaming && !cursor && spans.is_empty(), |d| d.h(px(TEXT_LINE)))
                        .into_any_element(),
                ),
                Block::Code(code) => out.push(
                    div()
                        .mt(px(2.))
                        .mb(px(10.))
                        .px(px(11.))
                        .py(px(9.))
                        .rounded(px(7.))
                        .bg(code_block_bg())
                        .font_family(MONO_FONT)
                        .text_size(px(CODE_SIZE))
                        .line_height(px(CODE_LINE))
                        .text_color(code_block_text())
                        .child(code.clone())
                        .into_any_element(),
                ),
            }
        }
        out
    }

    fn render_thread(&self, window: &Window) -> impl IntoElement {
        div().id("thread").flex_shrink(1.).min_h(px(0.)).overflow_y_scroll().track_scroll(&self.scroll).px(px(PAD_X)).children(
            self.thread.exchanges.iter().map(|ex| {
                div()
                    .pt(px(12.))
                    .when(!ex.question.is_empty(), |d| {
                        d.child(
                            div().text_color(text_3()).text_size(px(SMALL_SIZE)).line_height(px(SMALL_LINE)).mb(px(3.)).child(ex.question.clone()),
                        )
                    })
                    .when(!ex.answer.is_empty() || ex.streaming, |d| d.children(self.render_answer(&ex.answer, ex.streaming, window)))
                    .when_some(ex.note.clone(), |d, note| {
                        d.child(div().text_color(text_3()).text_size(px(SMALL_SIZE)).line_height(px(SMALL_LINE)).child(note))
                    })
            }),
        )
    }

    fn render_footer(&self) -> impl IntoElement {
        let kbd = |k: &'static str| {
            div().text_size(px(10.5)).line_height(px(14.)).text_color(text_2()).bg(kbd_bg()).rounded(px(4.)).px(px(5.)).py(px(1.)).child(k)
        };
        div().flex().flex_none().justify_end().border_t_1().border_color(divider()).px(px(10.)).py(px(7.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(7.))
                .py(px(4.))
                .text_size(px(12.))
                .text_color(text_1())
                .child("Replace selection")
                .child(div().flex().gap(px(3.)).child(kbd("ctrl")).child(kbd("↵"))),
        )
    }
}

impl Render for Popup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let quote = self.quote.as_ref().map(|q| {
            div()
                .flex_none()
                .mt(px(QUOTE_TOP))
                .mx(px(PAD_X))
                .pl(px(11.))
                .border_l_2()
                .border_color(quote_rule())
                .text_color(text_2())
                .line_clamp(QUOTE_MAX_LINES)
                .text_ellipsis()
                .when(q.prose, |d| d.text_size(px(SMALL_SIZE)).line_height(px(SMALL_LINE)))
                .when(!q.prose, |d| d.font_family(MONO_FONT).text_size(px(CODE_SIZE)).line_height(px(CODE_LINE)))
                .child(q.text.clone())
        });
        let in_settings = self.settings.is_some();
        let quote = quote.filter(|_| !in_settings);
        let has_thread = self.thread.answered() && !in_settings;
        let project_name = self.attached_project().and_then(|p| p.root.file_name().map(|n| n.to_string_lossy().into_owned()));
        let input_row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .px(px(PAD_X))
            .pt(px(INPUT_PAD_TOP))
            .pb(px(INPUT_PAD_BOTTOM))
            .when(has_thread || in_settings, |d| d.mt(px(4.)).border_t_1().border_color(divider()))
            .child(self.input.clone())
            .when_some(project_name.filter(|_| !in_settings), |d, name| {
                d.child(
                    div()
                        .flex_none()
                        .max_w(px(140.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(12.))
                        .text_color(text_3())
                        .child(name),
                )
            });
        let entity = cx.entity();
        let max_h = self.placement.max_height;
        let card = div()
            .relative()
            .w(px(CARD_WIDTH))
            .max_h(px(max_h))
            .flex()
            .flex_col()
            .bg(card_bg())
            .rounded(px(RADIUS))
            .border_1()
            .border_color(hairline())
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.55),
                offset: point(px(0.), px(14.)),
                blur_radius: px(24.),
                spread_radius: px(-8.),
                inset: false,
            }])
            .font_family(UI_FONT)
            .text_size(px(TEXT_SIZE))
            .line_height(px(TEXT_LINE))
            .text_color(text_1())
            .children(quote)
            .when(has_thread, |d| d.child(self.render_thread(window)))
            .when(in_settings, |d| d.child(self.render_settings()))
            .child(input_row)
            .when(self.thread.replacement.is_some() && !self.thread.busy() && !in_settings, |d| d.child(self.render_footer()))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        entity.update(cx, |p, _| p.fit(bounds, window));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        div()
            .size_full()
            .p(px(SHADOW_PAD))
            .flex()
            .flex_col()
            .when(self.placement.above, |d| d.justify_end())
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::replace))
            .on_action(cx.listener(Self::on_close))
            .on_action(cx.listener(Self::detach))
            .on_action(cx.listener(Self::on_settings))
            .on_action(cx.listener(Self::on_up))
            .on_action(cx.listener(Self::on_down))
            .child(card)
    }
}

/// A fully transparent surface covering the monitor, just below the popup. It takes no
/// keyboard focus, so the popup keeps it; a click anywhere outside the card lands here and
/// closes the popup. (With on-demand focus instead, Hyprland's follow-mouse moved focus
/// away on the slightest pointer motion.)
pub struct Catcher {
    popup: Option<WindowHandle<Popup>>,
}

impl Render for Catcher {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().on_any_mouse_down(cx.listener(|this, _, _, cx| {
            if let Some(popup) = this.popup.take() {
                crate::debug!("click outside; closing");
                cx.defer(move |cx| {
                    let _ = popup.update(cx, |p, window, cx| p.close(window, cx));
                });
            }
        }))
    }
}

#[cfg(target_os = "linux")]
fn catcher_options(capture: &Capture) -> WindowOptions {
    let m = capture.monitor;
    options(
        Size::new(px(m.width), px(m.height)),
        point(px(0.), px(0.)),
        WindowKind::LayerShell(LayerShellOptions {
            namespace: "kishi-outside".into(),
            layer: Layer::Top,
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            keyboard_interactivity: KeyboardInteractivity::None,
            exclusive_zone: Some(px(-1.)),
            ..Default::default()
        }),
    )
}

#[cfg(target_os = "linux")]
fn layer_options(placement: &Placement, keyboard: KeyboardInteractivity) -> WindowKind {
    let (anchor, margin) = if placement.above {
        (Anchor::BOTTOM | Anchor::LEFT, (px(0.), px(0.), px((placement.edge - SHADOW_PAD).max(0.)), px((placement.left - SHADOW_PAD).max(0.))))
    } else {
        (Anchor::TOP | Anchor::LEFT, (px((placement.edge - SHADOW_PAD).max(0.)), px(0.), px(0.), px((placement.left - SHADOW_PAD).max(0.))))
    };
    WindowKind::LayerShell(LayerShellOptions {
        namespace: "kishi".into(),
        layer: Layer::Overlay,
        anchor,
        margin: Some(margin),
        keyboard_interactivity: keyboard,
        // Ignore other surfaces' reserved space (e.g. a bar), so margins are exact.
        exclusive_zone: Some(px(-1.)),
        ..Default::default()
    })
}

/// Linux: an overlay layer sized to the first guess, resized to the card as it grows.
#[cfg(target_os = "linux")]
fn popup_options(_capture: &Capture, placement: &Placement, guess: f32) -> WindowOptions {
    let size = Size::new(px(CARD_WIDTH + 2. * SHADOW_PAD), px(guess + 2. * SHADOW_PAD));
    options(size, point(px(0.), px(0.)), layer_options(placement, KeyboardInteractivity::Exclusive))
}

/// Elsewhere: a floating window at the tallest the card may get here, placed by its
/// top-left corner in screen coordinates.
#[cfg(not(target_os = "linux"))]
fn popup_options(capture: &Capture, placement: &Placement, _guess: f32) -> WindowOptions {
    let m = capture.monitor;
    let x = m.x + placement.left - SHADOW_PAD;
    let y = if placement.above { m.y + m.height - placement.edge - placement.max_height - SHADOW_PAD } else { m.y + placement.edge - SHADOW_PAD };
    let size = Size::new(px(CARD_WIDTH + 2. * SHADOW_PAD), px(placement.max_height + 2. * SHADOW_PAD));
    options(size, point(px(x), px(y)), WindowKind::PopUp)
}

/// Windows: the native handle of a GPUI window.
#[cfg(windows)]
fn hwnd(window: &Window) -> Option<windows_sys::Win32::Foundation::HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    // The trait's method: `Window` has its own `window_handle` (GPUI's handle).
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::Win32(win32) = handle.as_raw() else { return None };
    Some(win32.hwnd.get() as _)
}

/// Windows: limit the full-height window to the card. GPUI's input region does nothing
/// here, so without this the empty part of the window swallowed clicks meant for the app
/// below and showed the window's border. A window region clips both drawing and clicks.
/// A plain rectangle: a rounded region has no antialiasing and would cut the card's edge.
#[cfg(windows)]
fn clip_to_card(window: &Window, card: Bounds<gpui::Pixels>) {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, CreateRectRgn, DeleteObject, SetWindowRgn};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;

    let Some(hwnd) = hwnd(window) else { return };
    let scale = window.scale_factor();
    let device = |v: gpui::Pixels| (f32::from(v) * scale).round() as i32;
    // SAFETY: the handle is this live window's; on success the window owns the region,
    // otherwise it's deleted here.
    unsafe {
        // A region is measured from the window's outer corner, the card from its client
        // area, which GPUI insets by an invisible frame.
        let mut outer = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        let mut client = POINT { x: 0, y: 0 };
        if GetWindowRect(hwnd, &mut outer) == 0 || ClientToScreen(hwnd, &mut client) == 0 {
            return;
        }
        let (dx, dy) = (client.x - outer.left, client.y - outer.top);
        let region = CreateRectRgn(device(card.left()) + dx, device(card.top()) + dy, device(card.right()) + dx, device(card.bottom()) + dy);
        if !region.is_null() && SetWindowRgn(hwnd, region, 1) == 0 {
            DeleteObject(region);
        }
    }
}

fn options(size: Size<gpui::Pixels>, origin: gpui::Point<gpui::Pixels>, kind: WindowKind) -> WindowOptions {
    WindowOptions {
        titlebar: None,
        window_bounds: Some(WindowBounds::Windowed(Bounds { origin, size })),
        app_id: Some("kishi".into()),
        window_background: WindowBackgroundAppearance::Transparent,
        kind,
        ..Default::default()
    }
}

/// A first guess at the card height (the real height is measured after layout).
fn initial_height(quote: Option<&Quote>) -> f32 {
    let quote_h = quote
        .map(|q| {
            // About 62 prose or 54 monospace characters fit on a quote line; long lines wrap.
            let lines =
                if q.prose { q.text.chars().count().div_ceil(62) } else { q.text.lines().map(|l| l.chars().count().div_ceil(54).max(1)).sum() }
                    .clamp(1, QUOTE_MAX_LINES);
            QUOTE_TOP + lines as f32 * if q.prose { SMALL_LINE } else { CODE_LINE }
        })
        .unwrap_or(0.);
    quote_h + INPUT_PAD_TOP + TEXT_LINE + INPUT_PAD_BOTTOM + 2.
}

pub fn open(cx: &mut App, capture: Capture, received: Option<Instant>) -> Option<WindowHandle<Popup>> {
    open_with(cx, capture, received, None)
}

/// Open the popup; with `start_status`, it opens in settings showing that line.
pub fn open_with(cx: &mut App, capture: Capture, received: Option<Instant>, start_status: Option<String>) -> Option<WindowHandle<Popup>> {
    let placement = place(&capture);
    let class = capture.window.as_ref().map(|w| w.class.clone()).unwrap_or_default();
    let guess = initial_height(capture.selection.as_deref().map(|s| Quote::new(s, &class)).as_ref());
    let popup_opts = popup_options(&capture, &placement, guess);
    #[cfg(target_os = "linux")]
    let catcher_opts = catcher_options(&capture);
    let detect_input = (capture.window.clone(), capture.selection.clone());
    let config = Config::load();
    cx.global::<AppState>().registry.sync_custom(&config.providers);
    let first_run = config.model.is_none() && cx.global::<AppState>().registry.script().is_none();
    let handle = cx
        .open_window(popup_opts, |window, cx| {
            cx.new(|cx| {
                let mut p = Popup::new(capture, placement, window, cx);
                if first_run || start_status.is_some() {
                    p.open_settings(first_run, start_status, window, cx);
                }
                p
            })
        })
        .map_err(|e| eprintln!("kishi: couldn't open the popup: {e:#}"))
        .ok()?;
    // The catcher comes second so it doesn't delay the popup's first frame.
    #[cfg(target_os = "linux")]
    if let Ok(c) = cx.open_window(catcher_opts, |_, cx| cx.new(|_| Catcher { popup: None })) {
        let _ = c.update(cx, |c, _, _| c.popup = Some(handle));
        let _ = handle.update(cx, |p, _, _| p.catcher = Some(c));
    }
    // Windows doesn't let a background app take focus by showing a window: the hotkey
    // doesn't count as input to kishi.
    #[cfg(windows)]
    let _ = handle.update(cx, |_, window, _| {
        if let Some(hwnd) = hwnd(window) {
            // SAFETY: the popup's own live window.
            unsafe { crate::platform::windows::bring_to_front(hwnd) };
        }
    });
    let _ = handle.update(cx, |p, window, cx| p.detect_project(detect_input, window, cx));
    POPUP_OPEN.store(true, Ordering::SeqCst);
    cx.global_mut::<AppState>().popup = Some(handle);
    if let Some(received) = received.filter(|_| std::env::var_os("KISHI_DEBUG").is_some()) {
        handle
            .update(cx, |_, window, _| {
                window.on_next_frame(move |_, _| eprintln!("kishi: command → first frame {:?}", received.elapsed()));
            })
            .ok();
    }
    Some(handle)
}

pub fn close(cx: &mut App, handle: WindowHandle<Popup>) {
    handle.update(cx, |p, window, cx| p.close(window, cx)).ok();
    POPUP_OPEN.store(false, Ordering::SeqCst);
}

/// Open and immediately destroy an invisible surface, so the first real popup doesn't pay
/// for GPU and font setup (measured ~120-145 ms cold vs ~11 ms warm). Linux only: a
/// floating window elsewhere could flash on screen.
#[cfg(not(target_os = "linux"))]
pub fn warm_up(_cx: &mut App) {}

#[cfg(target_os = "linux")]
pub fn warm_up(cx: &mut App) {
    struct Blank;
    impl Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().font_family(UI_FONT).child(" ").child(div().font_family(MONO_FONT).child(" "))
        }
    }
    let placement = Placement { left: 0., edge: 0., above: false, max_height: 100. };
    let kind = layer_options(&placement, KeyboardInteractivity::None);
    let Ok(handle) = cx.open_window(options(Size::new(px(1.), px(1.)), point(px(0.), px(0.)), kind), |_, cx| cx.new(|_| Blank)) else {
        return;
    };
    handle
        .update(cx, |_, window, _| {
            window.on_next_frame(|window, _| window.remove_window());
        })
        .ok();
}
