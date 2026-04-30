//! Spec and element data types.
//!
//! A `Spec` is the on-the-wire representation of a UI tree. It mirrors the
//! flat shape used by [`vercel-labs/json-render`][upstream]:
//!
//! ```json
//! {
//!   "root": "card-1",
//!   "elements": {
//!     "card-1": { "type": "Card", "props": { "title": "Hello" }, "children": ["btn-1"] },
//!     "btn-1":  { "type": "Button", "props": { "label": "Click me" } }
//!   }
//! }
//! ```
//!
//! Element IDs are stable string keys chosen by the spec author (or the LLM that
//! generated the spec). They are how the renderer keys per-element state such
//! as `InputState` or `SelectState` between renders.
//!
//! [upstream]: https://github.com/vercel-labs/json-render

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Stable identifier for an element within a [`Spec`].
///
/// Kept as a plain `String` rather than a newtype so that consumers can freely
/// build, slice, and compare ids without conversion noise. If the API ever
/// needs to enforce id invariants, this is the spot to introduce a newtype.
pub type ElementId = String;

/// A complete UI tree to be rendered.
///
/// `Spec` is intentionally a flat map of elements keyed by id with a single
/// `root` pointer, rather than a recursive structure. This shape is friendly
/// to LLM streaming (elements arrive in arbitrary order) and to incremental
/// patching (mutate one entry without rewriting parents).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Spec {
    /// Id of the root element. Must be a key in [`Spec::elements`].
    pub root: ElementId,

    /// All elements in the tree, keyed by id.
    pub elements: HashMap<ElementId, Element>,
}

impl Spec {
    /// Look up an element by id.
    pub fn get(&self, id: &str) -> Option<&Element> {
        self.elements.get(id)
    }

    /// Get the root element, if it exists.
    pub fn root_element(&self) -> Option<&Element> {
        self.elements.get(&self.root)
    }

    /// Iterate over `(id, element)` pairs.
    pub fn iter(&self) -> impl Iterator<Item = (&ElementId, &Element)> {
        self.elements.iter()
    }
}

/// A single node in the UI tree.
///
/// `Element` is deliberately untyped on `props`: each component renderer is
/// responsible for deserializing the raw `serde_json::Value` into its own
/// strongly typed `Props` struct at the JSON boundary. This keeps the registry
/// homogeneous (one signature for every renderer) while still giving each
/// component compile-time prop validation and schemars-driven prompt
/// generation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Element {
    /// Component type name. Must match a key in the active registry.
    #[serde(rename = "type")]
    pub type_name: String,

    /// Raw props payload. Renderers deserialize this into their own
    /// `#[derive(Deserialize, JsonSchema)]` struct.
    ///
    /// May contain dynamic-prop expressions like `{ "$state": "/some/path" }`
    /// or `{ "$cond": ..., "$then": ..., "$else": ... }`; those are resolved by
    /// the expression evaluator before the renderer sees them.
    #[serde(default = "default_props")]
    pub props: serde_json::Value,

    /// Ordered list of child element ids. Children are rendered first so that
    /// component renderers receive already-rendered `AnyElement`s.
    #[serde(default)]
    pub children: Vec<ElementId>,

    /// Optional visibility expressions. The element is rendered only if every
    /// expression evaluates to truthy.
    ///
    /// Each entry has the same expression grammar as a dynamic prop value.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub visible: Vec<serde_json::Value>,

    /// Optional state-watch handlers. When the watched state path changes, the
    /// configured action is dispatched. Watchers do not fire on initial render.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub watch: HashMap<String, WatchHandler>,
}

impl Element {
    /// Construct a new element with the given type and props.
    pub fn new(type_name: impl Into<String>, props: serde_json::Value) -> Self {
        Self {
            type_name: type_name.into(),
            props,
            children: Vec::new(),
            visible: Vec::new(),
            watch: HashMap::new(),
        }
    }

    /// Builder: set the children list.
    pub fn with_children(
        mut self,
        children: impl IntoIterator<Item = impl Into<ElementId>>,
    ) -> Self {
        self.children = children.into_iter().map(Into::into).collect();
        self
    }

    /// Builder: append a single child id.
    pub fn child(mut self, id: impl Into<ElementId>) -> Self {
        self.children.push(id.into());
        self
    }

    /// Builder: add a visibility expression.
    pub fn visible_when(mut self, expr: serde_json::Value) -> Self {
        self.visible.push(expr);
        self
    }
}

/// Handler invoked when a watched state path changes.
///
/// Mirrors `json-render`'s `watch` shape:
///
/// ```json
/// "watch": {
///   "/form/country": {
///     "action": "loadCities",
///     "params": { "country": { "$state": "/form/country" } }
///   }
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchHandler {
    /// Action name to dispatch.
    pub action: String,

    /// Optional parameters payload. May contain dynamic-prop expressions; they
    /// are resolved against the current state at dispatch time.
    #[serde(default = "default_props", skip_serializing_if = "is_null")]
    pub params: serde_json::Value,
}

fn default_props() -> serde_json::Value {
    serde_json::Value::Object(Default::default())
}

fn is_null(v: &serde_json::Value) -> bool {
    v.is_null()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn deserializes_minimal_spec() {
        let s: Spec = serde_json::from_value(json!({
            "root": "a",
            "elements": {
                "a": { "type": "Card", "props": { "title": "Hi" }, "children": ["b"] },
                "b": { "type": "Button", "props": { "label": "Go" } }
            }
        }))
        .unwrap();

        assert_eq!(s.root, "a");
        let card = s.root_element().unwrap();
        assert_eq!(card.type_name, "Card");
        assert_eq!(card.children, vec!["b".to_string()]);

        let btn = s.get("b").unwrap();
        assert_eq!(btn.type_name, "Button");
        assert!(btn.children.is_empty());
        assert!(btn.visible.is_empty());
        assert!(btn.watch.is_empty());
    }

    #[test]
    fn defaults_props_when_missing() {
        let e: Element = serde_json::from_value(json!({ "type": "Spacer" })).unwrap();
        assert_eq!(e.type_name, "Spacer");
        assert!(e.props.is_object());
        assert!(e.children.is_empty());
    }

    #[test]
    fn parses_visibility_and_watch() {
        let e: Element = serde_json::from_value(json!({
            "type": "Alert",
            "props": { "message": "boom" },
            "visible": [{ "$state": "/hasError" }],
            "watch": {
                "/form/country": { "action": "loadCities", "params": { "x": 1 } }
            }
        }))
        .unwrap();

        assert_eq!(e.visible.len(), 1);
        let handler = e.watch.get("/form/country").unwrap();
        assert_eq!(handler.action, "loadCities");
        assert_eq!(handler.params, json!({ "x": 1 }));
    }

    #[test]
    fn builder_round_trip() {
        let e = Element::new("Card", json!({ "title": "T" }))
            .child("a")
            .child("b")
            .visible_when(json!({ "$state": "/show" }));

        assert_eq!(e.children, vec!["a".to_string(), "b".to_string()]);
        assert_eq!(e.visible.len(), 1);
    }
}
