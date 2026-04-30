//! Layout components: containers that arrange children.
//!
//! These are the structural primitives every spec needs. They're intentionally
//! thin wrappers around `gpui` and `gpui-component` styling helpers so that
//! the catalog prompt accurately reflects what the renderer can produce.

use gpui::{
    AnyElement, App, IntoElement, ParentElement, Styled as _, Window, div, prelude::FluentBuilder,
    px,
};
use gpui_component::{ActiveTheme as _, StyledExt as _};
use json_gpui::{RegistryBuilder, RenderCx};
use schemars::JsonSchema;
use serde::Deserialize;

/// Register all layout components into the given builder.
pub fn register(builder: RegistryBuilder) -> RegistryBuilder {
    builder
        .register::<CardProps, _>(
            "Card",
            "A bordered, padded container that groups related content. \
             Accepts any number of children stacked vertically. Use for \
             grouping form fields, summarizing tool results, or framing \
             primary content.",
            render_card,
        )
        .register::<VStackProps, _>(
            "VStack",
            "Vertical stack: lays children out top-to-bottom with optional \
             spacing between them. The default container for forms, lists, \
             and section bodies.",
            render_vstack,
        )
        .register::<HStackProps, _>(
            "HStack",
            "Horizontal stack: lays children out left-to-right with \
             optional spacing. Use for toolbars, button rows, and inline \
             groupings.",
            render_hstack,
        )
        .register::<SpacerProps, _>(
            "Spacer",
            "An invisible flexible spacer. When placed inside an HStack or \
             VStack it expands to fill remaining space, pushing siblings to \
             the edges. Takes no props.",
            render_spacer,
        )
        .register::<DividerProps, _>(
            "Divider",
            "A thin horizontal rule used to separate sections inside a \
             VStack. Has no children.",
            render_divider,
        )
}

/// Optional `gap` value used by stacks. Encoded as a small enum so the LLM
/// emits one of a known set rather than arbitrary pixel values.
#[derive(Debug, Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Gap {
    None,
    Xs,
    Sm,
    #[default]
    Md,
    Lg,
    Xl,
}

impl Gap {
    fn pixels(self) -> f32 {
        match self {
            Gap::None => 0.0,
            Gap::Xs => 2.0,
            Gap::Sm => 4.0,
            Gap::Md => 8.0,
            Gap::Lg => 16.0,
            Gap::Xl => 24.0,
        }
    }
}

/// Optional padding values used by `Card`. Same enum-of-sizes pattern as
/// [`Gap`] — keeps the model from emitting arbitrary numbers.
#[derive(Debug, Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Padding {
    None,
    Sm,
    #[default]
    Md,
    Lg,
}

impl Padding {
    fn pixels(self) -> f32 {
        match self {
            Padding::None => 0.0,
            Padding::Sm => 8.0,
            Padding::Md => 16.0,
            Padding::Lg => 24.0,
        }
    }
}

/// Cross-axis alignment for stacks. Mirrors flexbox `align-items` so it's
/// familiar to anyone coming from CSS / Tailwind.
#[derive(Debug, Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    Start,
    Center,
    End,
    #[default]
    Stretch,
}

/// Main-axis alignment for stacks. Mirrors flexbox `justify-content`.
///
/// `space-evenly` is intentionally omitted: the version of `gpui` this crate
/// targets does not expose `justify_evenly`, and emulating it via padding
/// would introduce a footgun for the LLM. Add it back when the upstream
/// styled API gains the method.
#[derive(Debug, Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Justify {
    #[default]
    Start,
    Center,
    End,
    Between,
    Around,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct CardProps {
    /// Optional title rendered as a heading at the top of the card.
    #[serde(default)]
    pub title: Option<String>,

    /// Inner padding. Defaults to `md`.
    #[serde(default)]
    pub padding: Padding,

    /// Vertical spacing between children. Defaults to `md`.
    #[serde(default)]
    pub gap: Gap,
}

fn render_card(
    props: &CardProps,
    cx: RenderCx<'_>,
    _window: &mut Window,
    app: &mut App,
) -> AnyElement {
    let theme = app.theme();
    let title = props.title.clone();
    let pad = px(props.padding.pixels());
    let gap = px(props.gap.pixels());

    div()
        .v_flex()
        .gap(gap)
        .p(pad)
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        .rounded_lg()
        .when_some(title, |this, t| {
            this.child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child(t),
            )
        })
        .children(cx.children)
        .into_any_element()
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct VStackProps {
    /// Spacing between children. Defaults to `md`.
    #[serde(default)]
    pub gap: Gap,

    /// Cross-axis (horizontal) alignment. Defaults to `stretch`.
    #[serde(default)]
    pub align: Align,

    /// Main-axis (vertical) alignment. Defaults to `start`.
    #[serde(default)]
    pub justify: Justify,

    /// Optional padding around the stack. Defaults to none.
    #[serde(default)]
    pub padding: Option<Padding>,
}

fn render_vstack(
    props: &VStackProps,
    cx: RenderCx<'_>,
    _window: &mut Window,
    _app: &mut App,
) -> AnyElement {
    let mut el = div().v_flex().gap(px(props.gap.pixels()));

    el = match props.align {
        Align::Start => el.items_start(),
        Align::Center => el.items_center(),
        Align::End => el.items_end(),
        Align::Stretch => el,
    };

    el = match props.justify {
        Justify::Start => el.justify_start(),
        Justify::Center => el.justify_center(),
        Justify::End => el.justify_end(),
        Justify::Between => el.justify_between(),
        Justify::Around => el.justify_around(),
    };

    if let Some(p) = props.padding {
        el = el.p(px(p.pixels()));
    }

    el.children(cx.children).into_any_element()
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct HStackProps {
    /// Spacing between children. Defaults to `md`.
    #[serde(default)]
    pub gap: Gap,

    /// Cross-axis (vertical) alignment. Defaults to `center`.
    #[serde(default = "default_hstack_align")]
    pub align: Align,

    /// Main-axis (horizontal) alignment. Defaults to `start`.
    #[serde(default)]
    pub justify: Justify,

    /// Optional padding around the stack. Defaults to none.
    #[serde(default)]
    pub padding: Option<Padding>,
}

fn default_hstack_align() -> Align {
    Align::Center
}

fn render_hstack(
    props: &HStackProps,
    cx: RenderCx<'_>,
    _window: &mut Window,
    _app: &mut App,
) -> AnyElement {
    let mut el = div().h_flex().gap(px(props.gap.pixels()));

    el = match props.align {
        Align::Start => el.items_start(),
        Align::Center => el.items_center(),
        Align::End => el.items_end(),
        Align::Stretch => el,
    };

    el = match props.justify {
        Justify::Start => el.justify_start(),
        Justify::Center => el.justify_center(),
        Justify::End => el.justify_end(),
        Justify::Between => el.justify_between(),
        Justify::Around => el.justify_around(),
    };

    if let Some(p) = props.padding {
        el = el.p(px(p.pixels()));
    }

    el.children(cx.children).into_any_element()
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct SpacerProps {}

fn render_spacer(
    _props: &SpacerProps,
    _cx: RenderCx<'_>,
    _window: &mut Window,
    _app: &mut App,
) -> AnyElement {
    div().flex_1().into_any_element()
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct DividerProps {}

fn render_divider(
    _props: &DividerProps,
    _cx: RenderCx<'_>,
    _window: &mut Window,
    app: &mut App,
) -> AnyElement {
    div()
        .h(px(1.0))
        .w_full()
        .bg(app.theme().border)
        .into_any_element()
}
