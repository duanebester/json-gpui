//! Navigation components: `Tabs`.
//!
//! Tabbed views where one of N panels is shown at a time, with a tab bar
//! across the top for switching between them. The selected index is bound
//! to the spec's state model so the active tab survives re-renders and
//! can be controlled programmatically by other actions.
//!
//! ## Spec shape
//!
//! `Tabs` is a *composite* component: it pairs a list of tab metadata
//! (provided via the `tabs` prop) with one child element per tab (provided
//! via the standard `children` array, in matching order). The component
//! renders a [`TabBar`](gpui_component::tab::TabBar) on top and shows the
//! single child whose index matches `selected_index`.
//!
//! ```json
//! {
//!   "type": "Tabs",
//!   "props": {
//!     "tabs": [
//!       { "label": "General" },
//!       { "label": "Advanced" }
//!     ],
//!     "selected_index": 0,
//!     "state_path": "/settings/active_tab"
//!   },
//!   "children": ["panel-general", "panel-advanced"]
//! }
//! ```
//!
//! ## Selection state
//!
//! Two parallel channels mirror the rest of the v0.2 form pack:
//!
//! - `state_path` — JSON Pointer; clicking a tab dispatches the built-in
//!   `setState` action with the new index. Pair with
//!   `selected_index: { "$state": "/settings/active_tab" }` for two-way
//!   binding.
//! - `on_change` — optional named action; receives the new index as
//!   `params`. Fires alongside `setState` when both are present.
//!
//! If neither is set the tab bar still renders and visually responds to
//! clicks (because `TabBar` updates `selected_index` only when *we* tell
//! it to, the bar will appear "stuck"); specs that rely on uncontrolled
//! tabs should at minimum bind `state_path` to a scratch path.
//!
//! ## Variants
//!
//! `gpui-component` exposes four [`TabVariant`](gpui_component::tab::TabVariant)
//! visuals (Tab, Pill, Segmented, Underline). The `variant` prop maps
//! directly onto these. Defaults to `tab` (the standard underlined-on-
//! select tab strip).
//!
//! ## What this component does *not* do
//!
//! - **No drag-to-reorder.** Tab order is fixed by the spec; reordering
//!   is the LLM's job to express via a new spec.
//! - **No closable tabs.** The close-button affordance is straightforward
//!   to add (one extra prop + one extra action) but isn't part of v0.2.
//! - **No icons.** Icon support is on the v0.3 list once the spec layer
//!   has a story for referencing icon names.

use gpui::{
    AnyElement, App, ElementId as GpuiElementId, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window,
};
use gpui_component::{
    Sizable as _,
    tab::{Tab as GpuiTab, TabBar, TabVariant as GpuiTabVariant},
    v_flex,
};
use json_gpui::{
    ActionDispatcher, RegistryBuilder, RenderCx,
    core::action::{SET_STATE_ACTION, SetStateParams},
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

/// Register navigation components on the given builder.
pub fn register(builder: RegistryBuilder) -> RegistryBuilder {
    builder.register::<TabsProps, _>(
        "Tabs",
        "A tab bar with one panel visible at a time. Provide tab metadata \
         in the `tabs` prop (one entry per tab) and the panel bodies as \
         the standard `children` array, in matching order. Bind \
         `selected_index` and `state_path` to a path in the state model \
         for two-way control of the active tab.",
        render,
    )
}

/// Visual variant for [`TabsProps`]. Mirrors
/// [`gpui_component::tab::TabVariant`].
#[derive(Debug, Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TabVariant {
    /// Standard tab strip with an underline indicator on the active tab.
    /// (Default.)
    #[default]
    Tab,
    /// Pill-style tabs: rounded buttons with a filled background on the
    /// active tab.
    Pill,
    /// Segmented control: connected buttons sharing a single border.
    Segmented,
    /// Underline-only tabs without a top border.
    Underline,
}

impl From<TabVariant> for GpuiTabVariant {
    fn from(v: TabVariant) -> Self {
        match v {
            TabVariant::Tab => GpuiTabVariant::Tab,
            TabVariant::Pill => GpuiTabVariant::Pill,
            TabVariant::Segmented => GpuiTabVariant::Segmented,
            TabVariant::Underline => GpuiTabVariant::Underline,
        }
    }
}

/// Visual size for [`TabsProps`].
#[derive(Debug, Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TabsSize {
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

/// One entry in the `tabs` array of [`TabsProps`].
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct TabEntry {
    /// Tab label rendered in the bar.
    pub label: String,

    /// When `true`, the tab is rendered in a disabled style and clicks
    /// are ignored. Defaults to `false`.
    #[serde(default)]
    pub disabled: bool,
}

/// Props accepted by the `Tabs` component.
///
/// `tabs.len()` and `children.len()` should match — the i'th panel is
/// shown when the i'th tab is active. If they don't match the component
/// renders as many tabs as the shorter array's length and ignores the
/// excess entries on the other side.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct TabsProps {
    /// Tab metadata, one entry per tab. The number of entries should
    /// equal the number of `children` element ids on the spec element.
    #[serde(default)]
    pub tabs: Vec<TabEntry>,

    /// Index of the currently selected tab. Bind via `$state` for
    /// controlled behavior. Defaults to `0`.
    #[serde(default)]
    pub selected_index: usize,

    /// Visual variant. Defaults to [`TabVariant::Tab`].
    #[serde(default)]
    pub variant: TabVariant,

    /// Visual size. Defaults to [`TabsSize::Md`].
    #[serde(default)]
    pub size: TabsSize,

    /// JSON Pointer into the state model. When set, every tab click
    /// dispatches the built-in `setState` action with the new index.
    #[serde(default)]
    pub state_path: Option<String>,

    /// Optional action dispatched on tab change. Receives the new index
    /// as `params`.
    #[serde(default)]
    pub on_change: Option<String>,
}

/// Dispatch a tab-selection change through both `setState` (when
/// `state_path` is configured) and the optional named host action.
///
/// Mirrors the helpers in `form.rs` / `input.rs`; duplicated here so the
/// modules stay independent.
fn dispatch_change(
    dispatcher: &ActionDispatcher,
    state_path: Option<&str>,
    on_change: Option<&str>,
    index: usize,
    window: &mut Window,
    app: &mut App,
) {
    let value = json!(index);
    if let Some(path) = state_path {
        let params = serde_json::to_value(SetStateParams {
            state_path: path.to_string(),
            value: value.clone(),
        })
        .unwrap_or(Value::Null);
        dispatcher.emit_with(SET_STATE_ACTION, &params, window, app);
    }
    if let Some(name) = on_change {
        dispatcher.emit_with(name, &value, window, app);
    }
}

fn render(
    props: &TabsProps,
    mut cx: RenderCx<'_>,
    _window: &mut Window,
    _app: &mut App,
) -> AnyElement {
    let bar_id: GpuiElementId =
        GpuiElementId::Name(SharedString::from(format!("json-gpui-tabs-{}", cx.id)));

    // Reconcile tabs/children lengths conservatively. The active panel is
    // the one whose index matches `selected_index`, clamped into the
    // children list so out-of-range values render the first panel rather
    // than nothing.
    let mut children = cx.take_children();
    let tab_count = props.tabs.len().min(children.len().max(props.tabs.len()));
    let panel_count = children.len();
    let active = props.selected_index.min(panel_count.saturating_sub(1));

    // Build the tab bar.
    let mut bar = TabBar::new(bar_id).selected_index(props.selected_index);

    bar = match props.size {
        TabsSize::Xs => bar.xsmall(),
        TabsSize::Sm => bar.small(),
        TabsSize::Md => bar,
        TabsSize::Lg => bar.large(),
    };

    // `gpui-component` exposes the variant via a builder method on TabBar
    // for some variants and on Tab for others — we set it on the bar so
    // every contained `Tab` inherits.
    bar = match props.variant {
        TabVariant::Tab => bar,
        TabVariant::Pill => bar.pill(),
        TabVariant::Segmented => bar.segmented(),
        TabVariant::Underline => bar.underline(),
    };

    let dispatcher = cx.dispatcher.clone();
    let state_path = props.state_path.clone();
    let on_change = props.on_change.clone();
    if state_path.is_some() || on_change.is_some() {
        bar = bar.on_click(move |ix, window, app| {
            dispatch_change(
                &dispatcher,
                state_path.as_deref(),
                on_change.as_deref(),
                *ix,
                window,
                app,
            );
        });
    }

    for entry in props.tabs.iter().take(tab_count) {
        let mut tab = GpuiTab::new().label(SharedString::from(entry.label.clone()));
        if entry.disabled {
            tab = tab.disabled(true);
        }
        bar = bar.child(tab);
    }

    // Drop everything except the active panel from the children list. We
    // do this by index so we don't have to require AnyElement: Clone.
    let active_panel = if panel_count == 0 {
        None
    } else if active < panel_count {
        Some(children.remove(active))
    } else {
        Some(children.remove(0))
    };

    let mut wrapper = v_flex().w_full().child(bar);
    if let Some(panel) = active_panel {
        wrapper = wrapper.child(panel);
    }
    wrapper.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tabs_props_default() {
        let p: TabsProps = serde_json::from_value(json!({})).unwrap();
        assert!(p.tabs.is_empty());
        assert_eq!(p.selected_index, 0);
        assert!(matches!(p.variant, TabVariant::Tab));
        assert!(matches!(p.size, TabsSize::Md));
        assert!(p.state_path.is_none());
        assert!(p.on_change.is_none());
    }

    #[test]
    fn tabs_props_round_trip() {
        let p: TabsProps = serde_json::from_value(json!({
            "tabs": [
                { "label": "One" },
                { "label": "Two", "disabled": true }
            ],
            "selected_index": 1,
            "variant": "pill",
            "size": "lg",
            "state_path": "/active_tab",
            "on_change": "tab_changed"
        }))
        .unwrap();
        assert_eq!(p.tabs.len(), 2);
        assert_eq!(p.tabs[0].label, "One");
        assert_eq!(p.tabs[1].label, "Two");
        assert!(p.tabs[1].disabled);
        assert_eq!(p.selected_index, 1);
        assert!(matches!(p.variant, TabVariant::Pill));
        assert!(matches!(p.size, TabsSize::Lg));
        assert_eq!(p.state_path.as_deref(), Some("/active_tab"));
        assert_eq!(p.on_change.as_deref(), Some("tab_changed"));
    }

    #[test]
    fn tab_variant_maps_to_gpui() {
        let v: GpuiTabVariant = TabVariant::Pill.into();
        assert!(matches!(v, GpuiTabVariant::Pill));
        let v: GpuiTabVariant = TabVariant::Segmented.into();
        assert!(matches!(v, GpuiTabVariant::Segmented));
        let v: GpuiTabVariant = TabVariant::Underline.into();
        assert!(matches!(v, GpuiTabVariant::Underline));
        let v: GpuiTabVariant = TabVariant::Tab.into();
        assert!(matches!(v, GpuiTabVariant::Tab));
    }
}
