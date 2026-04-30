//! Display components: `Markdown` and `Progress`.
//!
//! Stateless leaf widgets for rendering rich text and progress
//! indicators. Both are pure read-only views over their props — they
//! emit no actions and own no GPUI [`Entity`](gpui::Entity)-backed
//! state, so they live entirely in the renderer's stateless fast path.
//!
//! ## `Markdown`
//!
//! Wraps [`gpui_component::text::markdown`]. The source string is
//! rendered through `gpui-component`'s built-in CommonMark renderer
//! with theme-driven styling for headings, code blocks, lists, and
//! inline formatting. The element id from the spec is reused as the
//! `TextView`'s id so re-renders preserve any internal layout cache
//! `gpui-component` keeps per id.
//!
//! ```json
//! {
//!   "type": "Markdown",
//!   "props": { "source": "# Hello\n\nThis is **markdown**." }
//! }
//! ```
//!
//! ## `Progress`
//!
//! Wraps [`gpui_component::progress::Progress`]. A horizontal bar
//! showing 0–100 % completion, with an optional indeterminate
//! "loading" mode for in-flight work whose duration isn't known in
//! advance.
//!
//! ```json
//! {
//!   "type": "Progress",
//!   "props": { "value": 42 }
//! }
//! ```
//!
//! ## Stability
//!
//! Both components are deliberately minimal in v0.2. The Markdown
//! component does not yet expose:
//!
//! - Selectable text (defaults off; toggling needs a spec prop and is
//!   on the v0.3 list).
//! - Custom styling via [`TextViewStyle`](gpui_component::text::TextViewStyle).
//! - HTML rendering via [`html`](gpui_component::text::html) — add a
//!   `format: "html" | "markdown"` prop when there's a concrete need.
//!
//! `Progress` does not yet expose color variants, the circular
//! [`ProgressCircle`](gpui_component::progress::ProgressCircle)
//! variant, or sizing; those are mechanical follow-ons. The current
//! pinned `gpui-component` version (0.5.1) only ships a minimal
//! [`Progress`] type with `value()` and `bg()` builders — there is no
//! `loading` mode or size scale yet, and the `loading` prop on
//! [`ProgressProps`] is parsed but currently ignored. When the upstream
//! crate gains those builders, wire them through here.

use gpui::{AnyElement, App, ElementId as GpuiElementId, IntoElement, SharedString, Window};
use gpui_component::{progress::Progress as GpuiProgress, text::TextView};
use json_gpui::{RegistryBuilder, RenderCx};
use schemars::JsonSchema;
use serde::Deserialize;

/// Register `Markdown` and `Progress` on the given builder.
pub fn register(builder: RegistryBuilder) -> RegistryBuilder {
    builder
        .register::<MarkdownProps, _>(
            "Markdown",
            "A read-only block of rendered Markdown. Use for any \
             prose-heavy output where you want headings, lists, code \
             blocks, and emphasis to render natively rather than as \
             plain text. The source string is rendered with \
             gpui-component's built-in CommonMark renderer.",
            render_markdown,
        )
        .register::<ProgressProps, _>(
            "Progress",
            "A horizontal progress bar showing completion from 0 to \
             100. Set `loading: true` for an indeterminate state when \
             the duration isn't known. Use for file uploads, long-\
             running tool calls, and inline status indicators.",
            render_progress,
        )
}

// ---------- Markdown -------------------------------------------------------

/// Props accepted by the `Markdown` component.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct MarkdownProps {
    /// The Markdown source text. Rendered with gpui-component's
    /// built-in CommonMark renderer; theme colors are applied
    /// automatically.
    ///
    /// `#[serde(default)]` lets the renderer's null-scrub layer fall
    /// back to an empty string when an `$state` binding resolves to
    /// `null` (e.g. the path is unbound). See
    /// [`json_gpui::ComponentRenderer`] for the scrub rationale.
    #[serde(default)]
    pub source: String,
}

fn render_markdown(
    props: &MarkdownProps,
    cx: RenderCx<'_>,
    window: &mut Window,
    app: &mut App,
) -> AnyElement {
    let id: GpuiElementId =
        GpuiElementId::Name(SharedString::from(format!("json-gpui-md-{}", cx.id)));
    let source = SharedString::from(props.source.clone());
    // gpui-component 0.5.1 requires `&mut Window` and `&mut App` because
    // the `TextViewState` entity is created up front via
    // `window.use_keyed_state(...)`. The state is keyed off the same
    // [`ElementId`] we feed in, so successive renders for the same spec
    // element id share a single backing state.
    TextView::markdown(id, source, window, app).into_any_element()
}

// ---------- Progress -------------------------------------------------------

/// Visual size for [`ProgressProps`]. Mirrors the `gpui-component`
/// `Size` enum used by `Progress::small()` / `Progress::large()`.
#[derive(Debug, Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProgressSize {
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

/// Props accepted by the `Progress` component.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ProgressProps {
    /// Completion value, 0–100. Values outside that range are
    /// clamped by `gpui-component` itself.
    #[serde(default)]
    pub value: f32,

    /// When `true`, render the bar in indeterminate "loading" mode
    /// regardless of `value`. Use this for work whose total isn't
    /// known up front.
    #[serde(default)]
    pub loading: bool,

    /// Visual size. Defaults to [`ProgressSize::Md`].
    #[serde(default)]
    pub size: ProgressSize,
}

fn render_progress(
    props: &ProgressProps,
    _cx: RenderCx<'_>,
    _window: &mut Window,
    _app: &mut App,
) -> AnyElement {
    // `gpui-component` 0.5.1's `Progress::new()` is a no-arg constructor
    // and the type currently only supports `.value()` and `.bg()`. The
    // `size` and `loading` fields on [`ProgressProps`] are accepted at
    // the spec layer for forward compatibility (so authoring tools and
    // prompts don't have to change when the upstream type gains those
    // builders) but are ignored here. Re-wire when the dependency is
    // bumped.
    let _ = props.size;
    let _ = props.loading;
    GpuiProgress::new().value(props.value).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn markdown_props_round_trip() {
        let p: MarkdownProps = serde_json::from_value(json!({ "source": "# Hi\n\nbody" })).unwrap();
        assert_eq!(p.source, "# Hi\n\nbody");
    }

    #[test]
    fn markdown_props_default_when_missing() {
        // The renderer's null-scrub turns `null` props into missing
        // ones before this deserializer runs, so missing-as-empty is
        // the contract MarkdownProps actually has to honor.
        let p: MarkdownProps = serde_json::from_value(json!({})).unwrap();
        assert_eq!(p.source, "");
    }

    #[test]
    fn progress_props_default() {
        let p: ProgressProps = serde_json::from_value(json!({})).unwrap();
        assert_eq!(p.value, 0.0);
        assert!(!p.loading);
        assert!(matches!(p.size, ProgressSize::Md));
    }

    #[test]
    fn progress_props_round_trip() {
        let p: ProgressProps =
            serde_json::from_value(json!({ "value": 75.5, "loading": true, "size": "lg" }))
                .unwrap();
        assert_eq!(p.value, 75.5);
        assert!(p.loading);
        assert!(matches!(p.size, ProgressSize::Lg));
    }
}
