//! `Button` — wraps [`gpui_component::button::Button`].
//!
//! The simplest stateful interaction primitive in the standard pack: a
//! clickable button that emits a named action when pressed.
//!
//! ```json
//! {
//!   "type": "Button",
//!   "props": { "label": "Submit", "variant": "primary", "on_click": "submit_form" }
//! }
//! ```

use gpui::{AnyElement, ElementId, IntoElement, SharedString};
use gpui_component::{
    Disableable as _, Sizable as _,
    button::{Button as GpuiButton, ButtonVariants as _},
};
use json_gpui::{ComponentDef, RegistryBuilder, RenderCx};
use schemars::JsonSchema;
use serde::Deserialize;

/// Visual variant for [`ButtonProps`].
///
/// Mirrors the variants `gpui-component` exposes via `ButtonVariants`. The
/// `Default` variant is the "uncolored" button used as the catalog default
/// when the LLM omits the field.
#[derive(Debug, Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ButtonVariant {
    /// The default button style. Subdued, suitable for secondary actions.
    #[default]
    Default,
    /// Primary call-to-action button. Use for the dominant action in a view.
    Primary,
    /// Destructive action (delete, discard, sign out).
    Danger,
    /// Success / confirm action.
    Success,
    /// Warning action.
    Warning,
    /// Informational accent.
    Info,
    /// Outlined button. Border + transparent fill.
    Outline,
    /// Ghost button: text-only with hover background.
    Ghost,
    /// Link-styled button: blends into surrounding text.
    Link,
}

/// Visual size for [`ButtonProps`].
#[derive(Debug, Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ButtonSize {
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

/// Props accepted by the `Button` component.
///
/// All fields except `label` are optional. `on_click` is the action name
/// dispatched when the button is pressed; if omitted, the button is purely
/// decorative.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ButtonProps {
    /// Visible button text.
    pub label: String,

    /// Visual variant. Defaults to [`ButtonVariant::Default`].
    #[serde(default)]
    pub variant: ButtonVariant,

    /// Visual size. Defaults to [`ButtonSize::Md`].
    #[serde(default)]
    pub size: ButtonSize,

    /// Disable the button. Disabled buttons render greyed out and do not
    /// emit `on_click`.
    #[serde(default)]
    pub disabled: bool,

    /// Show a loading spinner instead of the label. Implies `disabled`.
    #[serde(default)]
    pub loading: bool,

    /// Action name dispatched on click. Omit for a non-interactive button.
    #[serde(default)]
    pub on_click: Option<String>,
}

/// Render a [`ButtonProps`] into a `gpui-component` button.
///
/// Wired into the standard registry by
/// [`crate::standard_registry`](crate::standard_registry).
pub fn render(
    props: &ButtonProps,
    cx: RenderCx<'_>,
    _window: &mut gpui::Window,
    _app: &mut gpui::App,
) -> AnyElement {
    let id = ElementId::Name(SharedString::from(format!("json-gpui-btn-{}", cx.id)));
    let label = SharedString::from(props.label.clone());

    let mut button = GpuiButton::new(id).label(label);

    button = match props.variant {
        ButtonVariant::Default => button,
        ButtonVariant::Primary => button.primary(),
        ButtonVariant::Danger => button.danger(),
        ButtonVariant::Success => button.success(),
        ButtonVariant::Warning => button.warning(),
        ButtonVariant::Info => button.info(),
        ButtonVariant::Outline => button.outline(),
        ButtonVariant::Ghost => button.ghost(),
        ButtonVariant::Link => button.link(),
    };

    button = match props.size {
        ButtonSize::Xs => button.xsmall(),
        ButtonSize::Sm => button.small(),
        ButtonSize::Md => button,
        ButtonSize::Lg => button.large(),
    };

    if props.disabled {
        button = button.disabled(true);
    }
    if props.loading {
        button = button.loading(true);
    }

    if let Some(action) = props.on_click.clone() {
        let dispatcher = cx.dispatcher.clone();
        button = button.on_click(move |_event, window, app| {
            dispatcher.emit(&action, window, app);
        });
    }

    button.into_any_element()
}

/// Catalog metadata for the `Button` component, useful when assembling a
/// custom registry that wants the standard [`ButtonProps`] schema and
/// description without committing to the full standard pack.
pub fn definition() -> ComponentDef {
    let schema = serde_json::to_value(schemars::schema_for!(ButtonProps))
        .unwrap_or_else(|_| serde_json::json!({ "type": "object" }));
    ComponentDef::new(
        "Button",
        "A clickable button. Use the `on_click` prop to dispatch a named action when pressed.",
        schema,
    )
}

/// Register `Button` on the given registry builder.
pub fn register(builder: RegistryBuilder) -> RegistryBuilder {
    builder.register::<ButtonProps, _>(
        "Button",
        "A clickable button. Use the `on_click` prop to dispatch a named action when pressed.",
        render,
    )
}
