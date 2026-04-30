//! Form-input components: `Checkbox`, `Switch`, and `Slider`.
//!
//! These cover the simplest interactive controls beyond `Button`. They
//! share a single contract for emitting changes back to the host:
//!
//! - `on_change` — optional action name dispatched whenever the value
//!   changes. The new value is passed as the action's `params`.
//! - `state_path` — optional JSON Pointer; when present, every change
//!   automatically dispatches the built-in `setState` action against
//!   that path. This is the closest equivalent to React's controlled-
//!   input pattern: bind the prop's `value` (or `checked`) to a
//!   `$state` expression, set `state_path` to the same path, and the
//!   widget round-trips through the [`StateModel`](json_gpui::core::state::StateModel).
//!
//! `Checkbox` and `Switch` are stateless — `gpui-component` provides
//! plain `RenderOnce` widgets for both, so we simply construct a fresh
//! one each frame keyed on the element id. `Slider` is stateful: its
//! drag-interaction lives inside a
//! [`SliderState`](gpui_component::slider::SliderState) entity that
//! must persist across renders, so the renderer fetches-or-creates the
//! entity through [`RenderCx::get_or_insert_state`] and subscribes to
//! its [`SliderEvent`](gpui_component::slider::SliderEvent) the first
//! time the state is constructed.

use gpui::{AppContext as _, ElementId as GpuiElementId, Entity, IntoElement, SharedString};
use gpui_component::{
    Disableable as _,
    checkbox::Checkbox as GpuiCheckbox,
    slider::{Slider as GpuiSlider, SliderEvent, SliderState},
    switch::Switch as GpuiSwitch,
};
use json_gpui::{
    ActionDispatcher, RegistryBuilder, RenderCx,
    core::action::{SET_STATE_ACTION, SetStateParams},
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

/// Register every form component on the given builder.
pub fn register(builder: RegistryBuilder) -> RegistryBuilder {
    builder
        .register::<CheckboxProps, _>(
            "Checkbox",
            "A two-state toggle rendered as a square box with a checkmark. \
             Use for binary options in forms (\"I agree to the terms\", \
             feature flags, etc). Pair with `state_path` to two-way bind \
             into the spec's state model, or use `on_change` to dispatch a \
             named action with the new boolean as params.",
            render_checkbox,
        )
        .register::<SwitchProps, _>(
            "Switch",
            "A two-state toggle rendered as a sliding pill. Functionally \
             identical to `Checkbox`; use whichever matches the visual \
             affordance for the option (Switch reads as \"setting that \
             takes effect immediately\", Checkbox as \"item in a list of \
             selections\").",
            render_switch,
        )
        .register::<SliderProps, _>(
            "Slider",
            "A horizontal slider for picking a numeric value within a \
             range. Configure `min`, `max`, and `step`. Bind the value \
             with `state_path` (recommended) or hook the `on_change` \
             action for non-stateful flows.",
            render_slider,
        )
}

// ---------- Shared change-dispatch helpers ----------------------------------

/// When a form component changes, emit (1) an optional `setState` action
/// against `state_path`, and (2) an optional named action with the value
/// as its params. Both fire in that order so a host action handler observes
/// the updated state model.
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

// ---------- Checkbox --------------------------------------------------------

/// Props accepted by the `Checkbox` component.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct CheckboxProps {
    /// Optional label rendered to the right of the box.
    #[serde(default)]
    pub label: Option<String>,

    /// Whether the box is checked. Bind via `$state` for two-way data flow.
    #[serde(default)]
    pub checked: bool,

    /// Disable the checkbox. Disabled checkboxes ignore clicks.
    #[serde(default)]
    pub disabled: bool,

    /// Action name dispatched on toggle. Receives the new boolean as
    /// params.
    #[serde(default)]
    pub on_change: Option<String>,

    /// JSON Pointer into the state model. When set, every toggle also
    /// dispatches the built-in `setState` action to write the new value.
    #[serde(default)]
    pub state_path: Option<String>,
}

fn render_checkbox(
    props: &CheckboxProps,
    cx: RenderCx<'_>,
    _window: &mut gpui::Window,
    _app: &mut gpui::App,
) -> gpui::AnyElement {
    let id: GpuiElementId = SharedString::from(format!("json-gpui-checkbox-{}", cx.id)).into();
    let mut checkbox = GpuiCheckbox::new(id).checked(props.checked);

    if let Some(label) = props.label.as_ref() {
        checkbox = checkbox.label(SharedString::from(label.clone()));
    }
    if props.disabled {
        checkbox = checkbox.disabled(true);
    }

    let dispatcher = cx.dispatcher.clone();
    let state_path = props.state_path.clone();
    let on_change = props.on_change.clone();
    if state_path.is_some() || on_change.is_some() {
        checkbox = checkbox.on_click(move |checked, window, app| {
            let value = json!(*checked);
            dispatch_change(
                &dispatcher,
                state_path.as_deref(),
                on_change.as_deref(),
                &value,
                window,
                app,
            );
        });
    }

    checkbox.into_any_element()
}

// ---------- Switch ----------------------------------------------------------

/// Props accepted by the `Switch` component.
///
/// Same shape as [`CheckboxProps`]; the two are visually distinct but
/// semantically interchangeable.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SwitchProps {
    /// Optional label rendered next to the switch.
    #[serde(default)]
    pub label: Option<String>,

    /// Whether the switch is on. Bind via `$state` for two-way data flow.
    #[serde(default)]
    pub checked: bool,

    /// Disable the switch.
    #[serde(default)]
    pub disabled: bool,

    /// Action name dispatched on toggle. Receives the new boolean as
    /// params.
    #[serde(default)]
    pub on_change: Option<String>,

    /// JSON Pointer into the state model. When set, every toggle also
    /// dispatches the built-in `setState` action to write the new value.
    #[serde(default)]
    pub state_path: Option<String>,
}

fn render_switch(
    props: &SwitchProps,
    cx: RenderCx<'_>,
    _window: &mut gpui::Window,
    _app: &mut gpui::App,
) -> gpui::AnyElement {
    let id: GpuiElementId = SharedString::from(format!("json-gpui-switch-{}", cx.id)).into();
    let mut switch = GpuiSwitch::new(id).checked(props.checked);

    if let Some(label) = props.label.as_ref() {
        switch = switch.label(SharedString::from(label.clone()));
    }
    if props.disabled {
        switch = switch.disabled(true);
    }

    let dispatcher = cx.dispatcher.clone();
    let state_path = props.state_path.clone();
    let on_change = props.on_change.clone();
    if state_path.is_some() || on_change.is_some() {
        switch = switch.on_click(move |checked, window, app| {
            let value = json!(*checked);
            dispatch_change(
                &dispatcher,
                state_path.as_deref(),
                on_change.as_deref(),
                &value,
                window,
                app,
            );
        });
    }

    switch.into_any_element()
}

// ---------- Slider ----------------------------------------------------------

/// Props accepted by the `Slider` component.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SliderProps {
    /// Minimum allowed value. Defaults to `0.0`.
    #[serde(default)]
    pub min: Option<f32>,

    /// Maximum allowed value. Defaults to `100.0`.
    #[serde(default)]
    pub max: Option<f32>,

    /// Step granularity. Defaults to `1.0`.
    #[serde(default)]
    pub step: Option<f32>,

    /// Current value. Bind with `$state` and `state_path` for two-way data
    /// flow. If absent, the slider sits at `min` until the user drags.
    #[serde(default)]
    pub value: Option<f32>,

    /// Disable the slider.
    #[serde(default)]
    pub disabled: bool,

    /// Action name dispatched on every drag step. Receives the new
    /// numeric value as params.
    #[serde(default)]
    pub on_change: Option<String>,

    /// JSON Pointer into the state model. When set, every change also
    /// dispatches `setState` to write the new value.
    #[serde(default)]
    pub state_path: Option<String>,
}

/// Internal cache entry for a slider element. We hold both the
/// [`SliderState`] entity and a [`gpui::Subscription`] for the lifetime of
/// the cache slot so the subscription stays live exactly as long as the
/// state itself.
///
/// Deliberately not `Clone`: the subscription is one-shot, and renderers
/// only ever need a clone of the inner `Entity` (which is itself cheap
/// to clone). [`RenderCx::get_or_insert_state`] returns a `&mut SliderCache`
/// from which we extract that `Entity` clone.
struct SliderCache {
    state: Entity<SliderState>,
    _subscription: gpui::Subscription,
}

fn render_slider(
    props: &SliderProps,
    mut cx: RenderCx<'_>,
    window: &mut gpui::Window,
    app: &mut gpui::App,
) -> gpui::AnyElement {
    let min = props.min.unwrap_or(0.0);
    let max = props.max.unwrap_or(100.0);
    let step = props.step.unwrap_or(1.0);

    let dispatcher = cx.dispatcher.clone();
    let state_path = props.state_path.clone();
    let on_change = props.on_change.clone();

    // Construct (or reuse) the SliderState entity for this element id.
    // The first time we hit this id we also wire up a window-scoped
    // subscription so SliderEvent::Change values are routed back through
    // the spec's action dispatcher.
    //
    // We capture the prop-driven `value` separately so the closure passed
    // to `get_or_insert_state` can be `FnOnce` without consuming `props`.
    let initial_value = props.value;
    let entity = {
        let cache = cx.get_or_insert_state::<SliderCache, _>(window, app, move |window, app| {
            let state = app.new(|_| {
                let mut s = SliderState::new().min(min).max(max).step(step);
                if let Some(v) = initial_value {
                    s = s.default_value(v);
                }
                s
            });

            let subscription = window.subscribe::<SliderState, SliderEvent>(
                &state,
                app,
                move |_, event, window, app| {
                    let SliderEvent::Change(slider_value) = event;
                    let n = slider_value.end();
                    let value = match serde_json::Number::from_f64(n as f64) {
                        Some(num) => Value::Number(num),
                        None => Value::Null,
                    };
                    dispatch_change(
                        &dispatcher,
                        state_path.as_deref(),
                        on_change.as_deref(),
                        &value,
                        window,
                        app,
                    );
                },
            );

            SliderCache {
                state,
                _subscription: subscription,
            }
        });
        cache.state.clone()
    };

    // Push any prop-driven `value` changes into the cached state. We
    // intentionally do *not* re-apply min/max/step on every render —
    // they're snapshotted at construction time and the LLM should issue
    // a fresh element id if it wants different bounds. Doing otherwise
    // would either require private getters that `gpui-component` does
    // not expose, or replace the state wholesale every frame, dropping
    // the active drag.
    if let Some(v) = props.value {
        entity.update(app, |s, cx| {
            if (s.value().end() - v).abs() > f32::EPSILON {
                s.set_value(v, window, cx);
            }
        });
    }

    let mut slider = GpuiSlider::new(&entity);
    if props.disabled {
        slider = slider.disabled(true);
    }
    slider.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn checkbox_props_round_trip() {
        let p: CheckboxProps = serde_json::from_value(json!({
            "label": "Agree",
            "checked": true,
            "on_change": "agree",
            "state_path": "/form/agree"
        }))
        .unwrap();
        assert_eq!(p.label.as_deref(), Some("Agree"));
        assert!(p.checked);
        assert_eq!(p.on_change.as_deref(), Some("agree"));
        assert_eq!(p.state_path.as_deref(), Some("/form/agree"));
    }

    #[test]
    fn switch_props_default() {
        let p: SwitchProps = serde_json::from_value(json!({})).unwrap();
        assert!(p.label.is_none());
        assert!(!p.checked);
        assert!(!p.disabled);
        assert!(p.on_change.is_none());
        assert!(p.state_path.is_none());
    }

    #[test]
    fn slider_props_round_trip() {
        let p: SliderProps = serde_json::from_value(json!({
            "min": 0.0,
            "max": 10.0,
            "step": 0.5,
            "value": 3.5,
            "state_path": "/volume"
        }))
        .unwrap();
        assert_eq!(p.min, Some(0.0));
        assert_eq!(p.max, Some(10.0));
        assert_eq!(p.step, Some(0.5));
        assert_eq!(p.value, Some(3.5));
        assert_eq!(p.state_path.as_deref(), Some("/volume"));
    }
}
