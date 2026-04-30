//! `Input` — single-line and multi-line text input.
//!
//! Wraps [`gpui_component::input::Input`] and its backing
//! [`InputState`](gpui_component::input::InputState) entity. Because
//! `InputState` owns the rope-backed editor buffer, focus state, blink
//! cursor, and undo history, it must persist across re-renders for the
//! input to feel native; `SpecView`'s per-element-id stateful cache
//! handles that automatically via [`RenderCx::get_or_insert_state`].
//!
//! ## Change dispatch
//!
//! Like the rest of the v0.2 form pack, `Input` ships with two parallel
//! channels for getting values back to the host:
//!
//! - `state_path` — JSON Pointer; every change dispatches the built-in
//!   `setState` action so the new string lands in the shared
//!   [`StateModel`](json_gpui::core::state::StateModel) and any other
//!   `$state` reads pick it up on the next render.
//! - `on_change` — optional named action; dispatched alongside
//!   `setState` (or on its own, if `state_path` is omitted) with the
//!   new string as `params`.
//!
//! Plus one input-specific channel:
//!
//! - `on_submit` — fired when the user presses <kbd>Enter</kbd> in a
//!   single-line input. Receives the current value as `params`.
//!
//! ## Controlled inputs
//!
//! When a spec sets `value: { "$state": "/some/path" }` and `state_path`
//! to the same path, the renderer behaves as a controlled input: typing
//! mutates the state model, the next render resolves the new value, and
//! the renderer pushes it back into [`InputState`] only if it actually
//! differs (so we never fight the user's caret position mid-typing).
//!
//! ## What this component is *not*
//!
//! - **Not LSP-aware.** `gpui-component`'s `InputState` supports LSP
//!   completions, hovers, and diagnostics out of the box, but exposing
//!   that to the spec layer is out of scope for v0.2.
//! - **Not a code editor.** Multi-line mode is plain-text only;
//!   syntax highlighting requires the `highlighter` integration that's
//!   deferred to a future component (`CodeEditor`).
//! - **Not focused automatically.** Specs that want autofocus should
//!   manage that in the host via `cx.focus_handle()` on the cached
//!   state. Surfacing this through props is on the v0.3 list.

use gpui::{AppContext as _, Entity, IntoElement, SharedString};
use gpui_component::{
    Sizable as _,
    input::{Input as GpuiInput, InputEvent, InputState},
};
use json_gpui::{
    ActionDispatcher, RegistryBuilder, RenderCx,
    core::action::{SET_STATE_ACTION, SetStateParams},
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

/// Visual size for [`InputProps`]. Mirrors the `gpui-component` `Size`
/// scale, exposed as a small enum so the catalog prompt enumerates the
/// allowed values rather than letting the LLM emit free-form pixel
/// counts.
#[derive(Debug, Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InputSize {
    /// Extra small.
    Xs,
    /// Small.
    Sm,
    /// Medium (default).
    #[default]
    Md,
    /// Large.
    Lg,
}

/// Props accepted by the `Input` component.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct InputProps {
    /// Placeholder text shown when the input is empty.
    #[serde(default)]
    pub placeholder: Option<String>,

    /// Current (or initial) value. When paired with `state_path` and a
    /// `$state` binding, the input behaves as a controlled component.
    #[serde(default)]
    pub value: Option<String>,

    /// Visual size. Defaults to [`InputSize::Md`].
    #[serde(default)]
    pub size: InputSize,

    /// Render the input as a multi-line textarea. Defaults to `false`
    /// (single-line).
    #[serde(default)]
    pub multiline: bool,

    /// Mask the input as a password field. Implies single-line; ignored
    /// when `multiline` is true.
    #[serde(default)]
    pub masked: bool,

    /// Show a clear (×) button when the input is non-empty.
    #[serde(default)]
    pub cleanable: bool,

    /// Disable the input. Disabled inputs render greyed-out and ignore
    /// keystrokes.
    #[serde(default)]
    pub disabled: bool,

    /// JSON Pointer into the state model. When set, every keystroke
    /// dispatches the built-in `setState` action with the new value.
    #[serde(default)]
    pub state_path: Option<String>,

    /// Optional action dispatched on every value change. Receives the
    /// new string as `params`.
    #[serde(default)]
    pub on_change: Option<String>,

    /// Optional action dispatched when <kbd>Enter</kbd> is pressed in a
    /// single-line input. Receives the current string as `params`. Has
    /// no effect in multi-line inputs (where Enter inserts a newline).
    #[serde(default)]
    pub on_submit: Option<String>,
}

/// Internal cache entry for an input element. Holds the [`InputState`]
/// entity itself plus the [`gpui::Subscription`] that routes its
/// events back through the spec's action dispatcher.
///
/// Deliberately not `Clone`: subscriptions are one-shot. Renderers
/// extract the [`Entity`] clone they need from the `&mut InputCache`
/// returned by [`RenderCx::get_or_insert_state`].
struct InputCache {
    state: Entity<InputState>,
    _subscription: gpui::Subscription,
}

/// Register the `Input` component on the given builder.
pub fn register(builder: RegistryBuilder) -> RegistryBuilder {
    builder.register::<InputProps, _>(
        "Input",
        "A text input. Use single-line by default, set `multiline: true` \
         for a textarea. Bind the value with `state_path` (recommended) so \
         every keystroke writes through to the spec's state model. Use \
         `on_submit` to handle <Enter> in single-line inputs.",
        render,
    )
}

/// Dispatch a change to both the optional `setState` action and the
/// optional named host action, in that order. Mirrors the helper in
/// `form.rs`; duplicated here so the two modules stay independent.
fn dispatch_change(
    dispatcher: &ActionDispatcher,
    state_path: Option<&str>,
    on_change: Option<&str>,
    value: &Value,
    window: &mut gpui::Window,
    app: &mut gpui::App,
) {
    if let Some(path) = state_path {
        let params = serde_json::to_value(SetStateParams {
            state_path: path.to_string(),
            value: value.clone(),
        })
        .unwrap_or(Value::Null);
        dispatcher.emit_with(SET_STATE_ACTION, &params, window, app);
    }
    if let Some(name) = on_change {
        dispatcher.emit_with(name, value, window, app);
    }
}

fn render(
    props: &InputProps,
    mut cx: RenderCx<'_>,
    window: &mut gpui::Window,
    app: &mut gpui::App,
) -> gpui::AnyElement {
    // Capture per-render values that the cache-init closure needs to
    // own. We can't move `props` itself because the renderer signature
    // hands us `&InputProps`.
    let placeholder_init: Option<SharedString> = props.placeholder.clone().map(SharedString::from);
    let initial_value: Option<SharedString> = props.value.clone().map(SharedString::from);
    let multiline = props.multiline;
    let masked = props.masked;

    let dispatcher = cx.dispatcher.clone();
    let state_path_for_change = props.state_path.clone();
    let on_change_for_change = props.on_change.clone();
    let state_path_for_submit = props.state_path.clone();
    let on_submit_action = props.on_submit.clone();

    // Fetch-or-create the InputState entity. On first construction we
    // wire a window-scoped subscription that funnels every Change /
    // PressEnter event back through the spec's action dispatcher.
    let entity: Entity<InputState> = {
        let cache = cx.get_or_insert_state::<InputCache, _>(window, app, move |window, app| {
            let state = app.new(|cx| {
                let mut s = InputState::new(window, cx);
                if multiline {
                    s = s.multi_line(true);
                } else if masked {
                    s = s.masked(true);
                }
                if let Some(p) = placeholder_init {
                    s = s.placeholder(p);
                }
                if let Some(v) = initial_value {
                    s = s.default_value(v);
                }
                s
            });

            // Subscribe to the input's events. We re-read the current
            // text on every event because `InputEvent::Change` doesn't
            // carry a payload — `gpui-component` keeps the canonical
            // text in the `InputState` entity itself.
            let state_for_sub = state.clone();
            let subscription = window.subscribe::<InputState, InputEvent>(
                &state,
                app,
                move |_, event, window, app| {
                    match event {
                        InputEvent::Change => {
                            let value = state_for_sub.read(app).value();
                            let json_value = Value::String(value.to_string());
                            dispatch_change(
                                &dispatcher,
                                state_path_for_change.as_deref(),
                                on_change_for_change.as_deref(),
                                &json_value,
                                window,
                                app,
                            );
                        }
                        InputEvent::PressEnter { .. } => {
                            if let Some(name) = on_submit_action.as_deref() {
                                let value = state_for_sub.read(app).value();
                                let json_value = Value::String(value.to_string());
                                // Submit also writes through `state_path`
                                // when present, so a host that listens
                                // exclusively to the submit action sees
                                // the latest state model on dispatch.
                                if let Some(path) = state_path_for_submit.as_deref() {
                                    let params = serde_json::to_value(SetStateParams {
                                        state_path: path.to_string(),
                                        value: json_value.clone(),
                                    })
                                    .unwrap_or(Value::Null);
                                    dispatcher.emit_with(SET_STATE_ACTION, &params, window, app);
                                }
                                dispatcher.emit_with(name, &json_value, window, app);
                            }
                        }
                        // Focus / Blur are not surfaced to the spec
                        // layer in v0.2. Adding them is straightforward
                        // when there's a concrete use case.
                        InputEvent::Focus | InputEvent::Blur => {}
                    }
                },
            );

            InputCache {
                state,
                _subscription: subscription,
            }
        });
        cache.state.clone()
    };

    // Push placeholder updates and prop-driven `value` updates into the
    // cached state. We compare before writing so we don't reset the
    // caret position on every render or fight the user's typing.
    if let Some(p) = props.placeholder.as_ref() {
        let p = SharedString::from(p.clone());
        entity.update(app, |s, cx| {
            s.set_placeholder(p, window, cx);
        });
    }

    if let Some(v) = props.value.as_ref() {
        let target: SharedString = v.clone().into();
        entity.update(app, |s, cx| {
            if s.value() != target {
                s.set_value(target, window, cx);
            }
        });
    }

    let mut input = GpuiInput::new(&entity);
    input = match props.size {
        InputSize::Xs => input.xsmall(),
        InputSize::Sm => input.small(),
        InputSize::Md => input,
        InputSize::Lg => input.large(),
    };
    if props.disabled {
        input = input.disabled(true);
    }
    if props.cleanable {
        input = input.cleanable(true);
    }

    input.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn input_props_round_trip() {
        let p: InputProps = serde_json::from_value(json!({
            "placeholder": "Email",
            "value": "user@example.com",
            "multiline": false,
            "state_path": "/form/email",
            "on_submit": "submit_form"
        }))
        .unwrap();
        assert_eq!(p.placeholder.as_deref(), Some("Email"));
        assert_eq!(p.value.as_deref(), Some("user@example.com"));
        assert!(!p.multiline);
        assert_eq!(p.state_path.as_deref(), Some("/form/email"));
        assert_eq!(p.on_submit.as_deref(), Some("submit_form"));
    }

    #[test]
    fn input_props_default() {
        let p: InputProps = serde_json::from_value(json!({})).unwrap();
        assert!(p.placeholder.is_none());
        assert!(p.value.is_none());
        assert!(!p.multiline);
        assert!(!p.masked);
        assert!(!p.cleanable);
        assert!(!p.disabled);
        assert!(p.state_path.is_none());
        assert!(p.on_change.is_none());
        assert!(p.on_submit.is_none());
    }

    #[test]
    fn input_size_defaults_to_md() {
        let p: InputProps = serde_json::from_value(json!({})).unwrap();
        assert!(matches!(p.size, InputSize::Md));
    }

    #[test]
    fn input_size_round_trip() {
        let p: InputProps = serde_json::from_value(json!({ "size": "lg" })).unwrap();
        assert!(matches!(p.size, InputSize::Lg));
    }
}
