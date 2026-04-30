//! Component registry: the binding between catalog component names and their
//! actual GPUI render functions.
//!
//! A [`Registry`] is the renderer-side counterpart to a
//! [`Catalog`](json_gpui_core::catalog::Catalog). The catalog says *what* a
//! component is (name, description, props schema); the registry says *how* to
//! render it.
//!
//! The pair is constructed together via [`RegistryBuilder::register`] (or the
//! [`register`] free function), which does three things in one step:
//!
//! 1. Generates a JSON Schema for the component's `Props` type using
//!    `schemars`.
//! 2. Records a [`ComponentDef`] in the registry's catalog.
//! 3. Stores a boxed render closure that knows how to deserialize raw JSON
//!    props into a typed `Props` struct and emit an `AnyElement`.
//!
//! This keeps prompt generation and runtime rendering perfectly in sync: every
//! component the LLM sees in the prompt is one the registry can actually
//! render, by construction.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{AnyElement, App, IntoElement as _, ParentElement as _, Window};
use json_gpui_core::catalog::{Catalog, ComponentDef};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::context::RenderCx;

/// Boxed render function signature stored in the [`Registry`].
///
/// Renderers receive *resolved* props via [`RenderCx::props`] — dynamic-prop
/// expressions like `{ "$state": "/x" }` have already been evaluated against
/// the active state model before this is called. Renderers registered via
/// [`RegistryBuilder::register`] never see this raw signature directly; the
/// builder wraps a typed-prop closure into one. Use [`RegistryBuilder::register_raw`]
/// when you want the untyped form.
///
/// ## Null-prop scrubbing
///
/// Before the typed-prop deserializer runs, [`RegistryBuilder::register`]
/// recursively strips `null` values out of the resolved props object.
/// This matches React/upstream-`json-render` semantics: a prop whose
/// dynamic expression resolves to `null` (the most common cause: a
/// `{ "$state": "/path" }` read against a path the host hasn't
/// populated) is treated as **absent**, letting `#[serde(default)]`
/// fields fall back to their default value rather than failing the
/// whole spec with `invalid type: null, expected …`. Without this,
/// LLM-emitted specs that bind a static text or boolean prop through
/// `$state` produce a wall of red error boxes the moment the user
/// interacts with anything stateful.
///
/// The scrub is recursive into nested objects and arrays so dynamic
/// expressions buried inside structured props (e.g. a `colors` object
/// or a `tabs` array) get the same treatment. Components that want to
/// observe a literal `null` value should use [`Self::register_raw`]
/// and inspect the raw [`serde_json::Value`] themselves.
pub type ComponentRenderer =
    Arc<dyn Fn(RenderCx<'_>, &mut Window, &mut App) -> AnyElement + Send + Sync + 'static>;

/// A registry of named components, paired with their catalog entries.
///
/// `Registry` is cheap to clone (`Arc`-backed) and intended to be shared
/// between every [`SpecView`](crate::SpecView) in an application. Build one at
/// startup and pass it down.
#[derive(Clone)]
pub struct Registry {
    inner: Arc<RegistryInner>,
}

struct RegistryInner {
    catalog: Catalog,
    renderers: HashMap<String, ComponentRenderer>,
}

impl Registry {
    /// Start a fresh registry builder.
    pub fn builder() -> RegistryBuilder {
        RegistryBuilder::default()
    }

    /// Look up a renderer by component name.
    pub fn renderer(&self, name: &str) -> Option<&ComponentRenderer> {
        self.inner.renderers.get(name)
    }

    /// Borrow the catalog this registry was built against.
    ///
    /// Use this for prompt generation, validation, or devtools introspection.
    pub fn catalog(&self) -> &Catalog {
        &self.inner.catalog
    }

    /// True if a renderer is registered for the given component name.
    pub fn contains(&self, name: &str) -> bool {
        self.inner.renderers.contains_key(name)
    }

    /// Number of registered components.
    pub fn len(&self) -> usize {
        self.inner.renderers.len()
    }

    /// True if no components are registered.
    pub fn is_empty(&self) -> bool {
        self.inner.renderers.is_empty()
    }

    /// Iterate registered component names in arbitrary order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.inner.renderers.keys().map(String::as_str)
    }
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            inner: Arc::new(RegistryInner {
                catalog: Catalog::new(),
                renderers: HashMap::new(),
            }),
        }
    }
}

impl std::fmt::Debug for Registry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Registry")
            .field("len", &self.len())
            .field(
                "components",
                &self.inner.renderers.keys().collect::<Vec<_>>(),
            )
            .finish()
    }
}

/// Mutable builder for assembling a [`Registry`].
///
/// ```ignore
/// use json_gpui::registry;
/// use serde::Deserialize;
/// use schemars::JsonSchema;
///
/// #[derive(Deserialize, JsonSchema)]
/// struct LabelProps { text: String }
///
/// let registry = registry()
///     .register::<LabelProps, _>("Label", "A static text label", |props, _cx, _w, _app| {
///         gpui::div().child(props.text.clone()).into_any_element()
///     })
///     .build();
/// ```
#[derive(Default)]
pub struct RegistryBuilder {
    catalog: Catalog,
    renderers: HashMap<String, ComponentRenderer>,
}

impl RegistryBuilder {
    /// Register a component with a typed `Props` struct.
    ///
    /// The `Props` type must derive both [`serde::Deserialize`] and
    /// [`schemars::JsonSchema`]. The schema is generated automatically and
    /// added to the catalog so the LLM prompt and the runtime renderer stay
    /// in lockstep.
    ///
    /// `render` is invoked at draw time with already-resolved props (dynamic
    /// expressions have been evaluated). It receives the typed props plus a
    /// [`RenderCx`] for child elements and action dispatch.
    ///
    /// Re-registering the same name overwrites the previous entry; this is
    /// useful for tests and for forking the standard pack.
    pub fn register<P, F>(
        mut self,
        name: impl Into<String>,
        description: impl Into<String>,
        render: F,
    ) -> Self
    where
        P: DeserializeOwned + JsonSchema + 'static,
        F: Fn(&P, RenderCx<'_>, &mut Window, &mut App) -> AnyElement + Send + Sync + 'static,
    {
        let name = name.into();
        let description = description.into();

        let schema_value = serde_json::to_value(schemars::schema_for!(P))
            .unwrap_or_else(|_| serde_json::json!({ "type": "object" }));

        self.catalog
            .register_component(ComponentDef::new(name.clone(), description, schema_value));

        let component_name = name.clone();
        let renderer: ComponentRenderer = Arc::new(
            move |cx: RenderCx<'_>, window: &mut Window, app: &mut App| {
                // Strip null values before typed deserialization so
                // unbound `$state` reads (which evaluate to `null`)
                // are treated as "use the default" rather than
                // breaking the whole element. See the module-level
                // doc on [`ComponentRenderer`] for the rationale.
                let mut props = cx.props.clone();
                scrub_nulls(&mut props);
                match serde_json::from_value::<P>(props) {
                    Ok(typed) => render(&typed, cx, window, app),
                    Err(err) => render_props_error(&component_name, &err),
                }
            },
        );

        self.renderers.insert(name, renderer);
        self
    }

    /// Register a component using a raw render function that receives the
    /// resolved props as `serde_json::Value` directly.
    ///
    /// Prefer [`Self::register`] for new code — it gives you typed props and
    /// auto-generated schema. This escape hatch exists for components whose
    /// prop shape is genuinely dynamic (a passthrough container, for example)
    /// or for adapter code wrapping legacy JSON contracts.
    pub fn register_raw<F>(
        mut self,
        name: impl Into<String>,
        description: impl Into<String>,
        props_schema: Value,
        render: F,
    ) -> Self
    where
        F: Fn(RenderCx<'_>, &mut Window, &mut App) -> AnyElement + Send + Sync + 'static,
    {
        let name = name.into();
        self.catalog
            .register_component(ComponentDef::new(name.clone(), description, props_schema));
        self.renderers.insert(name, Arc::new(render));
        self
    }

    /// Register a host-defined action with the underlying catalog so it
    /// appears in the generated LLM prompt. Action *dispatching* is wired
    /// separately on the `SpecView`; this only records the metadata.
    pub fn action(mut self, def: json_gpui_core::catalog::ActionDef) -> Self {
        self.catalog.register_action(def);
        self
    }

    /// Borrow the in-progress catalog. Useful when seeding a registry with
    /// pre-built component definitions before adding renderers.
    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// Mutably borrow the in-progress catalog. Use sparingly; prefer
    /// [`Self::register`] which keeps the catalog and renderer map in sync.
    pub fn catalog_mut(&mut self) -> &mut Catalog {
        &mut self.catalog
    }

    /// Number of components registered so far.
    pub fn len(&self) -> usize {
        self.renderers.len()
    }

    /// True if no components have been registered yet.
    pub fn is_empty(&self) -> bool {
        self.renderers.is_empty()
    }

    /// Finalize the registry.
    pub fn build(self) -> Registry {
        Registry {
            inner: Arc::new(RegistryInner {
                catalog: self.catalog,
                renderers: self.renderers,
            }),
        }
    }
}

impl std::fmt::Debug for RegistryBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RegistryBuilder")
            .field("len", &self.len())
            .finish_non_exhaustive()
    }
}

/// Free-function shorthand for [`RegistryBuilder::default`].
///
/// ```ignore
/// let registry = json_gpui::registry()
///     .register::<MyProps, _>("My", "...", |_, _, _, _| gpui::div().into_any_element())
///     .build();
/// ```
pub fn registry() -> RegistryBuilder {
    RegistryBuilder::default()
}

/// Free-function shorthand for registering a single component into a fresh
/// builder. Mostly useful in tests; production code typically chains
/// [`RegistryBuilder::register`] calls.
pub fn register<P, F>(
    name: impl Into<String>,
    description: impl Into<String>,
    render: F,
) -> RegistryBuilder
where
    P: DeserializeOwned + JsonSchema + 'static,
    F: Fn(&P, RenderCx<'_>, &mut Window, &mut App) -> AnyElement + Send + Sync + 'static,
{
    RegistryBuilder::default().register::<P, F>(name, description, render)
}

/// Render a small fallback element when a component's props fail to
/// deserialize against its registered `Props` type. The fallback is
/// intentionally visible (a div containing the component name and the parse
/// error) so misbehaving specs surface immediately during development rather
/// than being silently dropped.
fn render_props_error(component: &str, err: &serde_json::Error) -> AnyElement {
    let message = format!("[{component} props error: {err}]");
    gpui::div().child(message).into_any_element()
}

/// Recursively remove `null` values from a JSON tree.
///
/// - **Objects:** keys whose value is `null` (after recursive scrub of
///   nested children) are dropped entirely. This is what makes
///   `#[serde(default)]` fall back to the default for an unbound
///   `$state` prop instead of failing with `invalid type: null`.
/// - **Arrays:** entries that are `null` are *kept* (we'd rather hand
///   the deserializer a positional `null` it can reject loudly than
///   silently re-index a tuple-like array). Nested objects/arrays are
///   still scrubbed in place.
/// - **Scalars:** untouched.
///
/// This runs once per element render, so it must stay allocation-light:
/// objects are scrubbed in place via `Map::retain`, and we never clone
/// the tree.
fn scrub_nulls(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|_, v| {
                scrub_nulls(v);
                !v.is_null()
            });
        }
        Value::Array(items) => {
            for item in items.iter_mut() {
                scrub_nulls(item);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scrub_nulls_drops_null_object_entries() {
        let mut v = json!({ "text": null, "level": "h1" });
        scrub_nulls(&mut v);
        assert_eq!(v, json!({ "level": "h1" }));
    }

    #[test]
    fn scrub_nulls_recurses_into_nested_objects() {
        let mut v = json!({
            "outer": {
                "inner": null,
                "kept": 1
            }
        });
        scrub_nulls(&mut v);
        assert_eq!(v, json!({ "outer": { "kept": 1 } }));
    }

    #[test]
    fn scrub_nulls_drops_object_entries_that_become_empty_via_recursion() {
        // A nested object that contains only nulls is not itself dropped
        // — it becomes `{}`, which is a valid value for any optional
        // sub-struct. Dropping it would silently change the shape.
        let mut v = json!({ "outer": { "inner": null } });
        scrub_nulls(&mut v);
        assert_eq!(v, json!({ "outer": {} }));
    }

    #[test]
    fn scrub_nulls_preserves_array_positions() {
        // Arrays keep their length so positional deserialization (e.g.
        // tuples) doesn't get silently re-indexed. Nested objects
        // inside arrays are still scrubbed.
        let mut v = json!([1, null, { "inner": null, "kept": 2 }]);
        scrub_nulls(&mut v);
        assert_eq!(v, json!([1, null, { "kept": 2 }]));
    }

    #[test]
    fn scrub_nulls_leaves_non_null_scalars_alone() {
        let cases = vec![
            json!("string"),
            json!(42),
            json!(3.14),
            json!(true),
            json!(false),
        ];
        for original in cases {
            let mut v = original.clone();
            scrub_nulls(&mut v);
            assert_eq!(v, original);
        }
    }

    #[test]
    fn scrub_nulls_top_level_null_is_left_alone() {
        // Top-level null isn't an object key we can drop; the typed
        // deserializer will reject it loudly, which is the correct
        // behavior — a whole-prop-bag of `null` is a bug worth
        // surfacing.
        let mut v = Value::Null;
        scrub_nulls(&mut v);
        assert_eq!(v, Value::Null);
    }

    /// Reproduce the exact failure mode reported in the chat demo:
    /// the model wires `Switch.checked` through `{ "$state": "/x" }`
    /// against an unbound path, the evaluator returns `null`, and
    /// the typed-prop deserializer would otherwise blow up with
    /// `invalid type: null, expected a boolean`.
    ///
    /// After the registry's null-scrub, the same props bag must
    /// successfully deserialize into the typed struct with the
    /// `#[serde(default)]` field falling back to its default.
    #[test]
    fn scrub_lets_switch_style_null_props_round_trip() {
        #[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
        struct SwitchLikeProps {
            #[serde(default)]
            label: Option<String>,
            #[serde(default)]
            checked: bool,
            #[serde(default)]
            disabled: bool,
            #[serde(default)]
            on_change: Option<String>,
            #[serde(default)]
            state_path: Option<String>,
        }

        // Pre-scrub: this is what the evaluator hands the renderer
        // when the model emits `{ "checked": { "$state": "/notify" }, ... }`
        // and `/notify` is unbound.
        let mut props = json!({
            "label": null,
            "checked": null,
            "disabled": null,
            "on_change": null,
            "state_path": "/form/notify",
        });

        // Without the scrub, this would fail with
        // `invalid type: null, expected a boolean` at `checked`.
        let direct = serde_json::from_value::<SwitchLikeProps>(props.clone());
        assert!(
            direct.is_err(),
            "sanity: pre-scrub deserialization should fail on null bool"
        );

        scrub_nulls(&mut props);

        let typed: SwitchLikeProps =
            serde_json::from_value(props).expect("post-scrub deserialization succeeds");
        assert!(typed.label.is_none());
        assert!(!typed.checked);
        assert!(!typed.disabled);
        assert!(typed.on_change.is_none());
        assert_eq!(typed.state_path.as_deref(), Some("/form/notify"));
    }
}
