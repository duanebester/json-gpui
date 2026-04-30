//! System prompt construction for the chat demo.
//!
//! The prompt has three jobs, in order of importance:
//!
//! 1. **Constrain output to the registry's schema.** The registered
//!    [`Catalog`](json_gpui::core::catalog::Catalog) already documents
//!    every component and action; we lean on
//!    [`json_gpui_core::prompt::prompt`] to enumerate them so the model
//!    sees exactly the shapes the renderer can handle.
//! 2. **Eliminate prose.** Models love to wrap JSON in fences or prepend
//!    "Here you go!" sentences. The
//!    [`spec_extractor`](crate::spec_extractor) recovers from both, but
//!    a stricter prompt makes the cheap "whole-body parse" path hit on
//!    every reply, which keeps the demo snappy and the logs readable.
//! 3. **Encourage stable element ids.** The renderer caches stateful
//!    sub-entities (`Input`, `Slider`, …) keyed by element id, so
//!    reusing ids across turns lets typing/state persist when the user
//!    asks the model to tweak a UI rather than rebuild it.
//!
//! Everything here is plain text. There's deliberately no DSL, no
//!  templating, no per-call substitution: the prompt is the same on
//! every request and only changes when the registry does.
//!
//! See `docs/IMPL.md` §7.4 for the design rationale.

use json_gpui::Registry;
use json_gpui::core::prompt::{PromptOptions, prompt};

/// Build the full system prompt for a given registry.
///
/// Concatenates a strict header (rules the model must follow), the
/// catalog enumeration generated from the registry's components and
/// actions, and a short footer reiterating the most-violated rules.
///
/// The header/footer are intentionally short. Long preambles dilute
/// the model's attention; the catalog itself is the bulk of the
/// signal.
pub fn build(registry: &Registry) -> String {
    let mut out = String::with_capacity(8 * 1024);

    out.push_str(HEADER);
    out.push_str("\n\n");

    // Skip the generic overview from `prompt::prompt` — our `HEADER`
    // already says everything the model needs about the spec shape,
    // and saying it twice burns tokens for no benefit.
    out.push_str(&prompt(
        registry.catalog(),
        &PromptOptions {
            include_overview: false,
            include_actions: true,
            pretty_schemas: true,
        },
    ));

    out.push_str("\n\n");
    out.push_str(FOOTER);

    out
}

/// Header printed before the catalog. Describes the wire shape and the
/// non-negotiable formatting rules the extractor relies on.
const HEADER: &str = "\
You are a UI generator. Your only job is to translate the user's request into\n\
a single JSON object that conforms to the schema below. The host application\n\
will render that JSON directly into a native desktop UI.\n\
\n\
# Output rules\n\
\n\
1. Reply with **only** a single JSON object. No prose. No commentary. No\n\
   greeting. No closing remark. No code fences. No ```json markers.\n\
2. The very first character of your reply must be `{` and the very last\n\
   character must be `}`.\n\
3. Do not invent components, props, or actions that are not listed below.\n\
4. Every value in `children` must be an id that also appears as a key in\n\
   `elements`.\n\
5. `root` must be an id that appears as a key in `elements`.\n\
6. Element ids are short, descriptive, kebab-case strings (for example\n\
   `email-input`, `submit-button`, `volume-slider`). When the user asks for\n\
   a small edit to an existing UI, **reuse the same ids** for elements that\n\
   are conceptually unchanged so their state persists.\n\
7. Use **plain string literals** for static display text on `Label`,\n\
   `Heading`, `Markdown`, and `Alert`. Do **not** wrap static text in\n\
   `{ \"$state\": ... }`, `{ \"$template\": ... }`, or any other dynamic\n\
   expression unless the value is genuinely meant to read from a state\n\
   path that another component writes to via `state_path`. The host does\n\
   not pre-populate arbitrary state paths, so `$state` reads against\n\
   unbound paths resolve to `null` and render as empty text.\n\
8. Only use dynamic expressions (`$state`, `$template`, `$cond`,\n\
   `$computed`) when the value depends on a state path that an\n\
   interactive component (`Input`, `Switch`, `Slider`, `Checkbox`)\n\
   writes to via `state_path`. Static labels, headings, prose, and\n\
   alert messages should be plain strings.\n\
\n\
# Spec shape\n\
\n\
```\n\
{\n\
  \"root\": \"<element id>\",\n\
  \"elements\": {\n\
    \"<element id>\": {\n\
      \"type\": \"<ComponentName>\",\n\
      \"props\": { /* props matching that component's schema */ },\n\
      \"children\": [\"<child element id>\", ...],\n\
      \"visible\": [/* optional: list of expressions; element shows only\n\
                       when every expression is truthy */],\n\
      \"watch\": { /* optional: { \"/state/path\": { \"action\": \"name\",\n\
                                                    \"params\": {...} } } */ }\n\
    }\n\
  }\n\
}\n\
```\n\
\n\
# Dynamic prop expressions\n\
\n\
Prop values may be plain JSON, or one of these dynamic expressions:\n\
\n\
- `{ \"$state\": \"/json/pointer\" }` — read from the spec's state model.\n\
- `{ \"$cond\": <expr>, \"$then\": <value>, \"$else\": <value> }` — pick a\n\
  value based on a runtime condition.\n\
- `{ \"$template\": \"Hello, ${/user/name}!\" }` — string templating that\n\
  splices state values into surrounding text.\n\
- `{ \"$computed\": \"<fn>\", \"args\": { ... } }` — call a host-registered\n\
  pure function. Only use this if the host has registered the named fn.\n\
\n\
Form components (`Input`, `Switch`, `Slider`, `Checkbox`) take a\n\
`state_path` prop in addition to their normal `value`/`checked` prop. When\n\
both are set to the same JSON Pointer, the component is fully two-way\n\
bound: every interaction writes the new value into the state model and\n\
the next render reads it back via `$state`.";

/// Footer printed after the catalog. Restates the rules the model is
/// most likely to forget once the schema dump pushes the header out of
/// its working memory.
const FOOTER: &str = "\
# Reminders\n\
\n\
- Output **only** the JSON object. No fences, no prose, no preamble.\n\
- Every id used in `children` must exist as a key in `elements`.\n\
- `type` values must be drawn exactly from the component list above.\n\
- Prefer two-way binding (`state_path` + `$state`) over one-shot values\n\
  whenever the user is meant to interact with a control.\n\
- Static text on `Label`, `Heading`, `Markdown`, and `Alert` must be a\n\
  plain string. Never wrap a static caption, headline, paragraph, or\n\
  alert message in `{ \"$state\": ... }` — only use `$state` when the\n\
  value is meant to mirror a path another component writes to.";

#[cfg(test)]
mod tests {
    use super::*;
    use json_gpui_component::standard_registry;

    #[test]
    fn build_includes_header_footer_and_catalog() {
        let registry = standard_registry();
        let prompt = build(&registry);

        assert!(prompt.contains("UI generator"), "missing header");
        assert!(prompt.contains("# Reminders"), "missing footer");
        assert!(
            prompt.contains("# Components"),
            "missing catalog component section"
        );
    }

    #[test]
    fn build_lists_every_registered_component() {
        let registry = standard_registry();
        let prompt = build(&registry);

        for name in registry.names() {
            let header = format!("## {name}");
            assert!(
                prompt.contains(&header),
                "system prompt missing entry for component `{name}`"
            );
        }
    }

    #[test]
    fn build_skips_the_generic_overview() {
        // Our header already covers the same ground; the generic
        // overview from `prompt::prompt` would just duplicate it.
        let registry = standard_registry();
        let prompt = build(&registry);
        assert!(
            !prompt.contains("# UI Spec Format"),
            "generic overview should be suppressed"
        );
    }
}
