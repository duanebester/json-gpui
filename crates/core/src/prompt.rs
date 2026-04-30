//! Generate an LLM system prompt that describes a [`Catalog`].
//!
//! The prompt enumerates every registered component and action, along with
//! their JSON Schema for props/params, so a model can be constrained to emit
//! specs that conform to the catalog's contract.
//!
//! This is the Rust analogue of `catalog.prompt()` in
//! [`@json-render/core`](https://github.com/vercel-labs/json-render).

use crate::catalog::Catalog;

/// Options controlling [`prompt`] output.
#[derive(Debug, Clone)]
pub struct PromptOptions {
    /// Include a top-level overview describing the JSON spec format.
    ///
    /// Defaults to `true`.
    pub include_overview: bool,

    /// Include the action catalog.
    ///
    /// Defaults to `true`.
    pub include_actions: bool,

    /// Pretty-print embedded JSON Schemas.
    ///
    /// Defaults to `true`.
    pub pretty_schemas: bool,
}

impl Default for PromptOptions {
    fn default() -> Self {
        Self {
            include_overview: true,
            include_actions: true,
            pretty_schemas: true,
        }
    }
}

/// Generate an LLM system prompt describing the given catalog.
///
/// The output is plain Markdown-flavored text intended to be concatenated into
/// a `system` message. It documents:
///
/// - The expected `{ root, elements }` JSON spec shape
/// - Every component, with description and props schema
/// - Every action, with description and params schema (when present)
///
/// # Example
///
/// ```ignore
/// let prompt = json_gpui_core::prompt::prompt(&catalog, &Default::default());
/// // hand `prompt` to your LLM as part of the system message
/// ```
pub fn prompt(catalog: &Catalog, options: &PromptOptions) -> String {
    let mut out = String::new();

    if options.include_overview {
        push_overview(&mut out);
    }

    push_components(&mut out, catalog, options);

    if options.include_actions && !catalog.actions.is_empty() {
        push_actions(&mut out, catalog, options);
    }

    out
}

/// Convenience wrapper around [`prompt`] using [`PromptOptions::default`].
pub fn prompt_default(catalog: &Catalog) -> String {
    prompt(catalog, &PromptOptions::default())
}

fn push_overview(out: &mut String) {
    out.push_str(
        "# UI Spec Format\n\
         \n\
         You generate user interfaces by emitting a JSON object that conforms\n\
         to the following shape:\n\
         \n\
         ```json\n\
         {\n  \"root\": \"<element id>\",\n  \"elements\": {\n    \"<element id>\": {\n      \"type\": \"<ComponentName>\",\n      \"props\": { /* props matching that component's schema */ },\n      \"children\": [\"<child element id>\", ...]\n    }\n  }\n}\n\
         ```\n\
         \n\
         Rules:\n\
         \n\
         - `root` must reference a key in `elements`.\n\
         - Every entry in `children` must reference another key in `elements`.\n\
         - `type` must be one of the components listed below; `props` must\n\
           match that component's schema exactly. Do not invent components,\n\
           props, or actions that are not listed.\n\
         - Element ids must be unique strings. Reuse the same id when you\n\
           want the same stateful element to persist across updates.\n\
         - Prop values may be plain JSON, or one of these dynamic\n\
           expressions:\n\
           - `{ \"$state\": \"/json/pointer\" }` — read from the state model\n\
           - `{ \"$cond\": <expr>, \"$then\": <value>, \"$else\": <value> }`\n\
           - `{ \"$template\": \"Hello, ${/user/name}!\" }`\n\
           - `{ \"$computed\": \"<fn>\", \"args\": { ... } }`\n\
         - Components may emit actions (see the action list). Wire them via\n\
           the prop documented for each component (commonly `on_click`,\n\
           `on_submit`, etc.); the value is the action name as a string.\n\
         \n",
    );
}

fn push_components(out: &mut String, catalog: &Catalog, options: &PromptOptions) {
    out.push_str("# Components\n\n");

    if catalog.components.is_empty() {
        out.push_str("_No components registered._\n\n");
        return;
    }

    // BTreeMap iteration is deterministic and alphabetical.
    for def in catalog.components.values() {
        out.push_str("## ");
        out.push_str(&def.name);
        out.push('\n');

        if !def.description.is_empty() {
            out.push('\n');
            out.push_str(&def.description);
            if !def.description.ends_with('\n') {
                out.push('\n');
            }
        }

        out.push_str("\nProps schema:\n\n");
        out.push_str("```json\n");
        out.push_str(&render_schema(&def.props_schema, options.pretty_schemas));
        out.push_str("\n```\n\n");
    }
}

fn push_actions(out: &mut String, catalog: &Catalog, options: &PromptOptions) {
    out.push_str("# Actions\n\n");
    out.push_str(
        "Components may invoke these named actions in response to user input.\n\
         Reference them by name (string) on the appropriate component prop.\n\n",
    );

    for def in catalog.actions.values() {
        out.push_str("## ");
        out.push_str(&def.name);
        out.push('\n');

        if !def.description.is_empty() {
            out.push('\n');
            out.push_str(&def.description);
            if !def.description.ends_with('\n') {
                out.push('\n');
            }
        }

        if let Some(schema) = def.params_schema.as_ref() {
            out.push_str("\nParams schema:\n\n");
            out.push_str("```json\n");
            out.push_str(&render_schema(schema, options.pretty_schemas));
            out.push_str("\n```\n\n");
        } else {
            out.push_str("\n_No parameters._\n\n");
        }
    }
}

fn render_schema(schema: &serde_json::Value, pretty: bool) -> String {
    let result = if pretty {
        serde_json::to_string_pretty(schema)
    } else {
        serde_json::to_string(schema)
    };
    result.unwrap_or_else(|_| "{}".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{ActionDef, Catalog, ComponentDef};
    use serde_json::json;

    fn obj_schema() -> serde_json::Value {
        json!({ "type": "object" })
    }

    #[test]
    fn overview_is_included_by_default() {
        let catalog = Catalog::new();
        let out = prompt_default(&catalog);
        assert!(out.contains("# UI Spec Format"));
        assert!(out.contains("\"root\""));
        assert!(out.contains("\"elements\""));
    }

    #[test]
    fn overview_can_be_disabled() {
        let catalog = Catalog::new();
        let out = prompt(
            &catalog,
            &PromptOptions {
                include_overview: false,
                ..Default::default()
            },
        );
        assert!(!out.contains("# UI Spec Format"));
    }

    #[test]
    fn components_are_listed_alphabetically() {
        let catalog = Catalog::builder()
            .component(ComponentDef::new(
                "Zebra",
                "Last alphabetically.",
                obj_schema(),
            ))
            .component(ComponentDef::new(
                "Apple",
                "First alphabetically.",
                obj_schema(),
            ))
            .build();

        let out = prompt_default(&catalog);
        let apple = out.find("## Apple").expect("Apple section");
        let zebra = out.find("## Zebra").expect("Zebra section");
        assert!(apple < zebra, "components must be sorted alphabetically");
    }

    #[test]
    fn actions_section_omitted_when_empty() {
        let catalog = Catalog::builder()
            .component(ComponentDef::new("Button", "A button.", obj_schema()))
            .build();

        let out = prompt_default(&catalog);
        assert!(!out.contains("# Actions"));
    }

    #[test]
    fn actions_with_and_without_params_render() {
        let catalog = Catalog::builder()
            .action(ActionDef::new("refresh", "Refresh the dashboard."))
            .action(
                ActionDef::new("open_url", "Open a URL in the system browser.").with_params_schema(
                    json!({
                        "type": "object",
                        "properties": { "url": { "type": "string" } },
                        "required": ["url"]
                    }),
                ),
            )
            .build();

        let out = prompt_default(&catalog);
        assert!(out.contains("## refresh"));
        assert!(out.contains("_No parameters._"));
        assert!(out.contains("## open_url"));
        assert!(out.contains("Params schema:"));
        assert!(out.contains("\"url\""));
    }

    #[test]
    fn empty_catalog_renders_placeholder() {
        let catalog = Catalog::new();
        let out = prompt_default(&catalog);
        assert!(out.contains("_No components registered._"));
    }
}
