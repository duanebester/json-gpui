//! Live LLM demo for `json-gpui`.
//!
//! Sends a user prompt to Anthropic's Messages API along with a
//! system prompt enumerating the registered component catalog,
//! parses the assistant reply into a [`Spec`], and hands the result
//! to a long-lived [`SpecView`] that re-renders in place.
//!
//! ## Running
//!
//! ```bash
//! export ANTHROPIC_API_KEY=sk-ant-...
//! cargo run -p chat
//! ```
//!
//! ## What this demonstrates
//!
//! - Building a system prompt from `Catalog::prompt(..)` so the model
//!   can only emit specs the registry knows how to render.
//! - Round-tripping a non-streaming `/v1/messages` request via
//!   `smol::unblock` so the foreground thread stays free.
//! - Reusing a single [`SpecView`] entity across turns so the
//!   stateful cache (Input/Slider state) survives between specs that
//!   reuse element ids.
//! - Tolerant spec extraction: fence-stripping and brace-walking
//!   recover from the most common ways models mangle JSON.
//!
//! ## What this does NOT demonstrate
//!
//! - Streaming partial specs. The whole assistant message is parsed
//!   as one shot. Streaming becomes additive polish in §7.5 of the
//!   implementation plan.
//! - Tool-call mode. The model emits raw text; we do not request
//!   `tool_use` blocks.
//! - Multi-turn editing context. We send the full conversation
//!   history on every request, but no special "previous spec" hint;
//!   the model edits by re-emitting a complete spec.

mod anthropic;
mod spec_extractor;
mod system_prompt;

use anyhow::Result;
use gpui::{
    AnyElement, App, AppContext as _, Application, ClickEvent, Context, Entity, InteractiveElement,
    IntoElement, KeyBinding, ParentElement as _, Render, SharedString, StatefulInteractiveElement,
    Styled as _, Window, WindowOptions, actions, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, IconName, Root, Sizable as _, TitleBar,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    label::Label,
    v_flex,
};
use json_gpui::{Spec, SpecView};
use json_gpui_component::standard_registry;

use crate::anthropic::{AnthropicReply, DEFAULT_MAX_TOKENS, DEFAULT_MODEL, Message, Request};

actions!(chat, [Quit]);

/// Initial spec rendered before the user sends their first prompt.
///
/// Hardcoded inline rather than loaded from a file so the example
/// stays a single-binary build with no asset pipeline. Swap to a
/// file include if you grow the welcome UI.
const WELCOME_SPEC: &str = r##"
{
  "root": "card",
  "elements": {
    "card": {
      "type": "Card",
      "props": { "title": "Generative UI demo", "padding": "lg", "gap": "md" },
      "children": ["heading", "blurb", "examples"]
    },
    "heading": {
      "type": "Heading",
      "props": { "text": "Ask for a UI", "level": "h1" }
    },
    "blurb": {
      "type": "Label",
      "props": {
        "text": "Type a prompt below — for example, \"Build me a login form with email, password, and a remember-me toggle\" — and Claude will emit a JSON spec that gets rendered live in this card."
      }
    },
    "examples": {
      "type": "Card",
      "props": { "padding": "md", "gap": "sm" },
      "children": ["ex-1", "ex-2", "ex-3"]
    },
    "ex-1": { "type": "Label", "props": { "text": "• A login form with email, password, and a remember-me switch." } },
    "ex-2": { "type": "Label", "props": { "text": "• A three-metric dashboard: revenue, users, churn." } },
    "ex-3": { "type": "Label", "props": { "text": "• A volume slider, a notifications toggle, and a save button." } }
  }
}
"##;

/// Pipeline status shown next to the input field. Drives the
/// loading indicator and error banner; nothing else inspects this.
#[derive(Debug, Clone)]
enum Status {
    Idle,
    Sending,
    Error(SharedString),
}

/// The chat surface itself.
///
/// Holds the input state for the prompt textarea, the long-lived
/// `SpecView` that displays the model's most recent spec, and the
/// running conversation history sent to Anthropic on each turn.
struct ChatView {
    input: Entity<InputState>,
    spec_view: Entity<SpecView>,
    history: Vec<Message>,
    status: Status,
    has_api_key: bool,
}

impl ChatView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let registry = standard_registry();

        // Parse the welcome spec eagerly so a build-time typo in
        // `WELCOME_SPEC` surfaces as a panic on launch rather than a
        // mysterious blank window.
        let initial_spec: Spec = serde_json::from_str(WELCOME_SPEC).expect("welcome spec parses");

        let spec_view = cx.new(|cx| {
            let view = SpecView::new(initial_spec, registry.clone(), window, cx);

            // Log every action that bubbles out of the rendered spec.
            // The demo doesn't route any of them anywhere meaningful;
            // they're here so you can see in stdout that interactions
            // are wired through.
            view.on_action(|name, params, _window, _cx| {
                println!("[chat] action `{name}` with params {params}");
            })
        });

        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .auto_grow(1, 4)
                .soft_wrap(true)
                .placeholder("Describe a UI to generate, then press Cmd+Enter (Ctrl+Enter on Linux/Windows)…")
        });

        // Press Cmd/Ctrl+Enter in the prompt input → submit. Plain
        // <Enter> inserts a newline (the textarea is auto-grow
        // multi-line) so users can compose multi-paragraph prompts
        // without the form running out from under them. The
        // `secondary: true` variant is dispatched by `gpui-component`
        // when the platform's secondary modifier is held — Cmd on
        // macOS, Ctrl elsewhere.
        cx.subscribe_in(
            &input,
            window,
            |this: &mut ChatView, _state, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { secondary: true }) {
                    this.submit(window, cx);
                }
            },
        )
        .detach();

        let has_api_key = std::env::var("ANTHROPIC_API_KEY")
            .ok()
            .filter(|k| !k.is_empty())
            .is_some();

        Self {
            input,
            spec_view,
            history: Vec::new(),
            status: Status::Idle,
            has_api_key,
        }
    }

    /// True while we have an in-flight request. Drives the spinner
    /// and the disabled state of the submit button + textarea.
    fn is_sending(&self) -> bool {
        matches!(self.status, Status::Sending)
    }

    /// Pull the current prompt out of the input, kick off a
    /// background round-trip, and update the status. The actual
    /// HTTP call happens on `smol`'s blocking pool via
    /// `smol::unblock` so the foreground thread is free to keep
    /// rendering the spinner.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_sending() || !self.has_api_key {
            return;
        }

        let prompt = self.input.read(cx).value().to_string();
        let prompt = prompt.trim().to_string();
        if prompt.is_empty() {
            return;
        }

        // Snapshot everything the background task needs before we
        // hand control to `cx.spawn_in`. The task closure is `'static`
        // so it must own these.
        let api_key = match std::env::var("ANTHROPIC_API_KEY") {
            Ok(key) if !key.is_empty() => key,
            _ => {
                self.status = Status::Error("ANTHROPIC_API_KEY not set".into());
                cx.notify();
                return;
            }
        };

        let registry = self.spec_view.read(cx).registry().clone();
        let system = system_prompt::build(&registry);

        self.history.push(Message::user(prompt.clone()));
        let messages = self.history.clone();

        // Clear the textarea and flip into the sending state. We do
        // this eagerly so the UI immediately reflects that the click
        // landed; if the request fails, the error banner will tell
        // the user what went wrong without restoring the prompt
        // (they can press <Up> via shell convention if needed —
        // `gpui-component`'s Input doesn't ship a history feature
        // and adding one is out of scope for the demo).
        self.input.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });

        self.status = Status::Sending;
        cx.notify();

        let spec_view = self.spec_view.clone();

        cx.spawn_in(window, async move |this, cx| {
            let result: Result<AnthropicReply> = smol::unblock(move || {
                anthropic::send_blocking(Request {
                    api_key: &api_key,
                    model: DEFAULT_MODEL,
                    system: &system,
                    messages: &messages,
                    max_tokens: DEFAULT_MAX_TOKENS,
                })
            })
            .await;

            match result {
                Ok(reply) => {
                    let reply_text = reply.text.clone();
                    match spec_extractor::extract(&reply_text) {
                        Ok(spec) => {
                            // Apply the new spec to the long-lived
                            // `SpecView`. Stateful sub-entities
                            // keyed by element ids that survive the
                            // swap (Input/Slider entities) are
                            // preserved automatically by the cache.
                            spec_view
                                .update(cx, |view, cx| view.set_spec(spec, cx))
                                .ok();

                            this.update(cx, |this, cx| {
                                this.history.push(Message::assistant(reply_text));
                                this.status = Status::Idle;
                                cx.notify();
                            })
                            .ok();
                        }
                        Err(err) => {
                            // The model replied but we couldn't
                            // recover a spec from it. Roll the
                            // assistant turn back out of the
                            // history so the next request doesn't
                            // confuse the model with its own bad
                            // output, and surface the error.
                            let message = format!("could not parse reply: {err}");
                            eprintln!("[chat] {message}\n--- raw ---\n{reply_text}\n--- end ---");
                            this.update(cx, |this, cx| {
                                this.status = Status::Error(message.into());
                                cx.notify();
                            })
                            .ok();
                        }
                    }
                }
                Err(err) => {
                    // Network or API error. Pop the user message we
                    // optimistically appended so retrying doesn't
                    // double-send.
                    let message = format!("request failed: {err}");
                    eprintln!("[chat] {message}");
                    this.update(cx, |this, cx| {
                        this.history.pop();
                        this.status = Status::Error(message.into());
                        cx.notify();
                    })
                    .ok();
                }
            }
        })
        .detach();
    }

    fn on_send_click(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.submit(window, cx);
    }

    /// Render a status footer below the prompt. Shows nothing in
    /// the idle case so the input doesn't shift around when the
    /// status flips on/off.
    fn render_status(&self, cx: &App) -> AnyElement {
        match &self.status {
            Status::Idle => div().h(px(0.)).into_any_element(),
            Status::Sending => div()
                .px_3()
                .py_1()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child("Generating UI…")
                .into_any_element(),
            Status::Error(msg) => div()
                .px_3()
                .py_2()
                .rounded_md()
                .border_1()
                .border_color(cx.theme().danger.opacity(0.6))
                .bg(cx.theme().danger.opacity(0.1))
                .text_sm()
                .text_color(cx.theme().danger_foreground)
                .child(format!("⚠ {msg}"))
                .into_any_element(),
        }
    }

    fn render_api_key_warning(&self, cx: &App) -> Option<AnyElement> {
        if self.has_api_key {
            return None;
        }
        Some(
            div()
                .px_3()
                .py_2()
                .rounded_md()
                .border_1()
                .border_color(cx.theme().warning.opacity(0.6))
                .bg(cx.theme().warning.opacity(0.1))
                .text_sm()
                .text_color(cx.theme().warning_foreground)
                .child(
                    "ANTHROPIC_API_KEY is not set. Export it in your shell and \
                     restart the app to enable the demo.",
                )
                .into_any_element(),
        )
    }
}

impl Render for ChatView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header = TitleBar::new().child(
            h_flex()
                .w_full()
                .py_1()
                .px_2()
                .justify_between()
                .child(Label::new("json-gpui · chat"))
                .child(
                    Label::new(SharedString::from(format!("model: {DEFAULT_MODEL}")))
                        .text_sm()
                        .text_color(cx.theme().muted_foreground),
                ),
        );

        // The rendered spec lives inside a scrollable container so a
        // model that emits a tall dashboard doesn't blow past the
        // window height.
        let canvas = div()
            .id("chat-canvas")
            .flex_1()
            .overflow_y_scroll()
            .p_4()
            .child(self.spec_view.clone());

        let send_button = Button::new("send")
            .icon(IconName::ArrowUp)
            .primary()
            .small()
            .loading(self.is_sending())
            .disabled(self.is_sending() || !self.has_api_key)
            .on_click(cx.listener(Self::on_send_click));

        let prompt_field = div().flex_1().child(
            Input::new(&self.input)
                .appearance(false)
                .disabled(self.is_sending() || !self.has_api_key),
        );

        let prompt_row = h_flex()
            .gap_2()
            .items_center()
            .p_2()
            .rounded_lg()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().popover)
            .child(prompt_field)
            .child(send_button);

        let footer = v_flex()
            .gap_2()
            .px_4()
            .pb_4()
            .when_some(self.render_api_key_warning(cx), |this, w| this.child(w))
            .child(prompt_row)
            .child(self.render_status(cx));

        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .child(header)
            .child(canvas)
            .child(footer)
    }
}

fn main() {
    // Surface a clearer error than "request failed" if the user
    // forgot the env var. The view also renders a banner; this
    // print is just so the terminal log explains it.
    if std::env::var("ANTHROPIC_API_KEY")
        .ok()
        .filter(|k| !k.is_empty())
        .is_none()
    {
        eprintln!(
            "[chat] ANTHROPIC_API_KEY is not set. The window will open in \
             read-only mode; export the key and restart to send prompts."
        );
    }

    let app = Application::new();

    app.run(move |cx| {
        // Required before any `gpui-component` widget renders.
        gpui_component::init(cx);

        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.on_action(|_: &Quit, cx| cx.quit());

        let window_opts = WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::centered(
                None,
                gpui::size(px(960.), px(720.)),
                cx,
            ))),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(SharedString::from("json-gpui chat")),
                appears_transparent: true,
                traffic_light_position: Some(gpui::point(px(9.), px(9.))),
            }),
            ..Default::default()
        };

        cx.spawn(async move |cx| {
            cx.open_window(window_opts, |window, cx| {
                let view = cx.new(|cx| ChatView::new(window, cx));
                cx.new(|cx| Root::new(view, window, cx))
            })
            .expect("failed to open chat window");
        })
        .detach();

        cx.activate(true);
    });
}
