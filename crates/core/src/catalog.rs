//! Catalog: a collection of [`ComponentDef`]s and [`ActionDef`]s describing what
//! a renderer (and therefore an LLM) is allowed to produce.
//!
//! A [`Catalog`] is the source of truth for prompt generation and for spec
//! validation. It is independent of any concrete renderer; the binding between
//! a component name and its actual draw code lives in the renderer's
//! `Registry` instead.
//!
//! Schemas are stored as plain `serde_json::Value` so this crate stays decoupled
//! from any particular schema-generation library. The renderer crate provides a
//! `register::<Props>(...)` helper that produces those values via `schemars` at
//! registration time.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Definition of a single component in a [`Catalog`].
///
/// Carries the human-readable description shown to the model plus a JSON
/// Schema for the component's props. The schema is what makes spec output
/// predictable: an LLM constrained to this schema can only emit prop shapes
/// the renderer knows how to handle.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComponentDef {
    /// Component name as referenced in a spec's `"type"` field, for example `"Button"`.
    pub name: String,

    /// Free-form description shown to the model in the catalog prompt.
    pub description: String,

    /// JSON Schema for the component's `props` object.
    ///
    /// Stored as a raw `serde_json::Value` so the core crate doesn't need to
    /// depend on a schema generator. Renderers typically fill this in via
    /// `serde_json::to_value(&schemars::schema_for!(Props))`.
    pub props_schema: serde_json::Value,
}

impl ComponentDef {
    /// Construct a new component definition with an explicit schema value.
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        props_schema: serde_json::Value,
    ) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            props_schema,
        }
    }

    /// Replace the schema. Useful when extending or annotating the schema
    /// after construction (for example, adding examples).
    pub fn with_props_schema(mut self, schema: serde_json::Value) -> Self {
        self.props_schema = schema;
        self
    }
}

/// Definition of a host-defined action that components may emit.
///
/// Actions are referenced in specs by string name (for example, `"submit_form"`).
/// The renderer surfaces them through an `ActionEmitter`; the host application
/// decides what they do.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionDef {
    /// The action name as referenced in spec props.
    pub name: String,

    /// Human-readable description shown to the LLM.
    pub description: String,

    /// Optional JSON Schema for the action's parameter shape. `None` means
    /// the action takes no params (or accepts opaque params the renderer
    /// does not validate).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params_schema: Option<serde_json::Value>,
}

impl ActionDef {
    /// Construct a new action with no parameter schema.
    pub fn new(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            params_schema: None,
        }
    }

    /// Attach a JSON Schema describing this action's parameter shape.
    pub fn with_params_schema(mut self, schema: serde_json::Value) -> Self {
        self.params_schema = Some(schema);
        self
    }
}

/// A catalog of components and actions a renderer / LLM can use.
///
/// Catalogs are normally constructed via [`Catalog::builder`] and then handed
/// off to both the renderer (which fulfills component names with draw code)
/// and the prompt generator (which turns the catalog into LLM instructions).
///
/// Component and action ordering is preserved deterministically by `BTreeMap`,
/// which keeps generated prompts stable across runs.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Catalog {
    /// Registered components, keyed by name.
    pub components: BTreeMap<String, ComponentDef>,

    /// Registered actions, keyed by name.
    pub actions: BTreeMap<String, ActionDef>,
}

impl Catalog {
    /// Create an empty catalog.
    pub fn new() -> Self {
        Self::default()
    }

    /// Start a fresh catalog builder.
    pub fn builder() -> CatalogBuilder {
        CatalogBuilder::default()
    }

    /// Register (or overwrite) a component definition.
    pub fn register_component(&mut self, def: ComponentDef) {
        self.components.insert(def.name.clone(), def);
    }

    /// Register (or overwrite) an action definition.
    pub fn register_action(&mut self, def: ActionDef) {
        self.actions.insert(def.name.clone(), def);
    }

    /// Look up a component definition by name.
    pub fn component(&self, name: &str) -> Option<&ComponentDef> {
        self.components.get(name)
    }

    /// Look up an action definition by name.
    pub fn action(&self, name: &str) -> Option<&ActionDef> {
        self.actions.get(name)
    }

    /// Borrow the component map.
    ///
    /// Used by [`crate::prompt::prompt`] to enumerate components in
    /// deterministic order.
    pub fn components(&self) -> &BTreeMap<String, ComponentDef> {
        &self.components
    }

    /// Borrow the action map.
    pub fn actions(&self) -> &BTreeMap<String, ActionDef> {
        &self.actions
    }

    /// Returns true if this catalog contains a component with the given name.
    pub fn has_component(&self, name: &str) -> bool {
        self.components.contains_key(name)
    }

    /// Returns true if this catalog contains an action with the given name.
    pub fn has_action(&self, name: &str) -> bool {
        self.actions.contains_key(name)
    }
}

/// Builder for assembling a [`Catalog`] fluently.
///
/// ```
/// use json_gpui_core::catalog::{ActionDef, Catalog, ComponentDef};
/// use serde_json::json;
///
/// let catalog = Catalog::builder()
///     .component(ComponentDef::new(
///         "Button",
///         "A clickable button",
///         json!({ "type": "object", "properties": { "label": { "type": "string" } } }),
///     ))
///     .component(ComponentDef::new(
///         "Card",
///         "A container",
///         json!({ "type": "object", "properties": { "title": { "type": "string" } } }),
///     ))
///     .action(ActionDef::new("ping", "No-op event for testing"))
///     .build();
///
/// assert!(catalog.has_component("Button"));
/// assert!(catalog.has_component("Card"));
/// assert!(catalog.has_action("ping"));
/// ```
#[derive(Debug, Default)]
pub struct CatalogBuilder {
    components: BTreeMap<String, ComponentDef>,
    actions: BTreeMap<String, ActionDef>,
}

impl CatalogBuilder {
    /// Register a component definition. Later calls with the same name overwrite earlier ones.
    pub fn component(mut self, def: ComponentDef) -> Self {
        self.components.insert(def.name.clone(), def);
        self
    }

    /// Register many component definitions at once.
    pub fn components<I: IntoIterator<Item = ComponentDef>>(mut self, defs: I) -> Self {
        for def in defs {
            self.components.insert(def.name.clone(), def);
        }
        self
    }

    /// Register an action definition. Later calls with the same name overwrite earlier ones.
    pub fn action(mut self, def: ActionDef) -> Self {
        self.actions.insert(def.name.clone(), def);
        self
    }

    /// Register many action definitions at once.
    pub fn actions<I: IntoIterator<Item = ActionDef>>(mut self, defs: I) -> Self {
        for def in defs {
            self.actions.insert(def.name.clone(), def);
        }
        self
    }

    /// Finalize the catalog.
    pub fn build(self) -> Catalog {
        Catalog {
            components: self.components,
            actions: self.actions,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn obj_schema() -> serde_json::Value {
        json!({ "type": "object" })
    }

    #[test]
    fn builder_assembles_components_and_actions() {
        let catalog = Catalog::builder()
            .component(ComponentDef::new(
                "Button",
                "A clickable button",
                obj_schema(),
            ))
            .component(ComponentDef::new("Card", "A container", obj_schema()))
            .action(ActionDef::new("ping", "No-op event for testing"))
            .build();

        assert!(catalog.has_component("Button"));
        assert!(catalog.has_component("Card"));
        assert!(catalog.has_action("ping"));
    }

    #[test]
    fn deterministic_iteration_order() {
        let catalog = Catalog::builder()
            .component(ComponentDef::new("ZComponent", "z", obj_schema()))
            .component(ComponentDef::new("AComponent", "a", obj_schema()))
            .component(ComponentDef::new("MComponent", "m", obj_schema()))
            .build();

        let names: Vec<&str> = catalog.components().keys().map(String::as_str).collect();
        assert_eq!(names, vec!["AComponent", "MComponent", "ZComponent"]);
    }

    #[test]
    fn later_components_overwrite_earlier_ones() {
        let catalog = Catalog::builder()
            .component(ComponentDef::new("Button", "first", obj_schema()))
            .component(ComponentDef::new("Button", "second", obj_schema()))
            .build();

        assert_eq!(catalog.component("Button").unwrap().description, "second");
        assert_eq!(catalog.components.len(), 1);
    }

    #[test]
    fn register_component_overwrites_existing() {
        let mut catalog = Catalog::new();
        catalog.register_component(ComponentDef::new("X", "first", obj_schema()));
        catalog.register_component(ComponentDef::new("X", "second", obj_schema()));
        assert_eq!(catalog.component("X").unwrap().description, "second");
    }

    #[test]
    fn action_def_with_params_schema_round_trips() {
        let def = ActionDef::new("open_url", "Open a URL").with_params_schema(json!({
            "type": "object",
            "properties": { "url": { "type": "string" } },
            "required": ["url"]
        }));
        let json = serde_json::to_value(&def).unwrap();
        let parsed: ActionDef = serde_json::from_value(json).unwrap();
        assert!(parsed.params_schema.is_some());
        assert_eq!(parsed.name, "open_url");
    }

    #[test]
    fn action_def_without_params_omits_field() {
        let def = ActionDef::new("refresh", "Refresh");
        let json = serde_json::to_value(&def).unwrap();
        assert!(json.get("params_schema").is_none());
    }
}
