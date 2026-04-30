//! `Alert` component — wraps `gpui_component::alert::Alert`.
//!
//! Renders a small banner with one of four severity levels (`info`, `success`,
//! `warning`, `error`) and an optional title above the message body.
//!
//! ## Example spec
//!
//! ```json
//! {
//!   "type": "Alert",
//!   "props": {
//!     "level": "error",
//!     "title": "Build failed",
//!     "message": "3 type errors in src/main.rs"
//!   }
//! }
//! ```

use gpui::{AnyElement, App, IntoElement, SharedString, Window};
use gpui_component::alert::Alert;
use json_gpui::{RegistryBuilder, RenderCx};
use schemars::JsonSchema;
use serde::Deserialize;

/// Severity level for an [`Alert`].
///
/// Maps onto the constructor variants of `gpui_component::alert::Alert`. The
/// `Default` is `Info`, matching shadcn/ui's neutral default.
#[derive(Debug, Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum AlertLevel {
    /// Neutral informational alert. (Default.)
    #[default]
    Info,
    /// Positive / success state, typically green.
    Success,
    /// Warning state, typically yellow/amber.
    Warning,
    /// Error / destructive state, typically red.
    Error,
}

/// Props for the [`Alert`] component.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct AlertProps {
    /// Severity level. Defaults to `info` when omitted.
    #[serde(default)]
    pub level: AlertLevel,

    /// Optional title rendered above the message in a heavier weight.
    #[serde(default)]
    pub title: Option<String>,

    /// Body text.
    ///
    /// `#[serde(default)]` lets the renderer's null-scrub layer fall
    /// back to an empty string when an `$state` binding resolves to
    /// `null` (e.g. the path is unbound). See
    /// [`json_gpui::ComponentRenderer`] for the scrub rationale.
    #[serde(default)]
    pub message: String,
}

/// Register the `Alert` component into a [`RegistryBuilder`].
///
/// Children are dropped — alerts are leaf nodes.
pub fn register(builder: RegistryBuilder) -> RegistryBuilder {
    builder.register::<AlertProps, _>(
        "Alert",
        "A small banner conveying status (info / success / warning / error). \
         Use for inline feedback like form validation, tool-call results, or \
         non-blocking notifications. Supports an optional title.",
        render,
    )
}

fn render(
    props: &AlertProps,
    cx: RenderCx<'_>,
    _window: &mut Window,
    _app: &mut App,
) -> AnyElement {
    // Stable element id keyed to the spec id, so gpui-component can preserve
    // any per-id animation state across renders.
    let id: SharedString = format!("json-gpui-alert-{}", cx.id).into();
    let message: SharedString = props.message.clone().into();

    let alert = match props.level {
        AlertLevel::Info => Alert::info(id, message),
        AlertLevel::Success => Alert::success(id, message),
        AlertLevel::Warning => Alert::warning(id, message),
        AlertLevel::Error => Alert::error(id, message),
    };

    let alert = match props.title.as_ref() {
        Some(title) => alert.title(SharedString::from(title.clone())),
        None => alert,
    };

    alert.into_any_element()
}
