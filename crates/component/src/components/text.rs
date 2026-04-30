//! Text-rendering components: `Label` and `Heading`.
//!
//! These are the simplest possible registrations in the standard pack —
//! pure leaf components with no children, no state, and a tiny prop
//! surface. They're useful both as building blocks for richer specs and
//! as a sanity check that the registry plumbing works end-to-end.

use gpui::{
    AnyElement, App, IntoElement, ParentElement as _, SharedString, Styled as _, Window, div, px,
};
use gpui_component::{ActiveTheme as _, label::Label as UiLabel};
use json_gpui::{RegistryBuilder, RenderCx};
use schemars::JsonSchema;
use serde::Deserialize;

/// Props for the `Label` component.
///
/// A static piece of text. The simplest registered component in the pack;
/// useful as both a building block and as a smoke test for new registries.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct LabelProps {
    /// The text to display.
    ///
    /// `#[serde(default)]` lets the renderer's null-scrub layer fall
    /// back to an empty string when an `$state` binding resolves to
    /// `null` (e.g. the path is unbound). See
    /// [`json_gpui::ComponentRenderer`] for the scrub rationale.
    #[serde(default)]
    pub text: String,
}

/// Render a `Label` element.
fn render_label(
    props: &LabelProps,
    _cx: RenderCx<'_>,
    _window: &mut Window,
    _app: &mut App,
) -> AnyElement {
    UiLabel::new(SharedString::from(props.text.clone())).into_any_element()
}

/// Heading levels recognized by the `Heading` component.
///
/// Mirrors the HTML `h1`–`h6` levels. The renderer maps each level to a
/// distinct font size; styling follows the active theme.
#[derive(Debug, Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum HeadingLevel {
    H1,
    #[default]
    H2,
    H3,
    H4,
    H5,
    H6,
}

impl HeadingLevel {
    /// Font size in pixels for this level.
    fn font_size_px(self) -> f32 {
        match self {
            HeadingLevel::H1 => 30.0,
            HeadingLevel::H2 => 24.0,
            HeadingLevel::H3 => 20.0,
            HeadingLevel::H4 => 18.0,
            HeadingLevel::H5 => 16.0,
            HeadingLevel::H6 => 14.0,
        }
    }
}

/// Props for the `Heading` component.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct HeadingProps {
    /// The heading text.
    ///
    /// `#[serde(default)]` lets the renderer's null-scrub layer fall
    /// back to an empty string when an `$state` binding resolves to
    /// `null`. See [`LabelProps::text`] for the rationale.
    #[serde(default)]
    pub text: String,

    /// Heading level (`h1`–`h6`). Defaults to `h2`.
    #[serde(default)]
    pub level: HeadingLevel,
}

/// Render a `Heading` element.
///
/// Heading is rendered as a `div` rather than a `Label` because we want
/// font-size and weight control via the styled API; the active theme's
/// foreground color is applied so headings adapt to light/dark mode.
fn render_heading(
    props: &HeadingProps,
    _cx: RenderCx<'_>,
    _window: &mut Window,
    app: &mut App,
) -> AnyElement {
    div()
        .text_size(px(props.level.font_size_px()))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(app.theme().foreground)
        .child(SharedString::from(props.text.clone()))
        .into_any_element()
}

/// Register the text components on the given builder.
///
/// Called by [`crate::standard_registry`]; exposed publicly so consumers
/// can compose a custom registry that includes only a subset of the pack.
pub fn register(builder: RegistryBuilder) -> RegistryBuilder {
    builder
        .register::<LabelProps, _>(
            "Label",
            "A short, single-line piece of static text. Use for inline \
             captions, field labels, and small annotations.",
            render_label,
        )
        .register::<HeadingProps, _>(
            "Heading",
            "A heading at one of six levels (h1–h6). Use to establish \
             visual hierarchy within a card or section.",
            render_heading,
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn label_props_round_trip() {
        let p: LabelProps = serde_json::from_value(json!({ "text": "hello" })).unwrap();
        assert_eq!(p.text, "hello");
    }

    #[test]
    fn label_props_default_when_missing() {
        // The renderer's null-scrub turns `null` props into missing
        // ones before this deserializer runs, so missing-as-empty is
        // the contract LabelProps actually has to honor.
        let p: LabelProps = serde_json::from_value(json!({})).unwrap();
        assert_eq!(p.text, "");
    }

    #[test]
    fn heading_props_round_trip() {
        let p: HeadingProps =
            serde_json::from_value(json!({ "text": "hi", "level": "h1" })).unwrap();
        assert_eq!(p.text, "hi");
        assert!(matches!(p.level, HeadingLevel::H1));
    }

    #[test]
    fn heading_props_default_when_missing() {
        let p: HeadingProps = serde_json::from_value(json!({})).unwrap();
        assert_eq!(p.text, "");
        assert!(matches!(p.level, HeadingLevel::H2));
    }

    #[test]
    fn heading_level_defaults_to_h2() {
        let p: HeadingProps = serde_json::from_value(json!({ "text": "hi" })).unwrap();
        assert!(matches!(p.level, HeadingLevel::H2));
    }
}
