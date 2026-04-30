# json-gpui

**Generative UI for [GPUI](https://gpui.rs).**

`json-gpui` is a Rust port and re-imagining of [Vercel Labs' `json-render`][upstream],
built natively for [GPUI](https://gpui.rs) and
[`gpui-component`](https://github.com/longbridge/gpui-component).

You describe a UI as a JSON spec — a tree of typed components drawn from a registry you build —
and it renders as a real, native GPUI view. Because every component's props are described by a
JSON Schema generated from the renderer's typed `Props` struct, an LLM can be constrained to
emit only specs the registry knows how to handle: AI generates the UI, you keep the guardrails.

```
User prompt ──▶ LLM + Catalog ──▶ JSON Spec ──▶ SpecView (GPUI) ──▶ Pixels
                      │                │              │
                  guardrailed      predictable     reactive
```

## Status

🚧 **Pre-alpha** (`v0.0.2`). APIs are unstable and component prop shapes will change before `0.1`.
Treat the standard pack as a reference design, not a stable contract.

## Why?

GPUI applications increasingly want to render dynamic, AI-generated UIs:

- Agentic chat apps that want richer responses than Markdown
- Tool calls that should surface forms, tables, and confirmations — not blobs of text
- Dashboards and reports whose layout is described, not coded

`json-gpui` provides the layer between an LLM and `gpui-component`'s widget set.

## Workspace

| Crate                 | Purpose                                                                                                                                                                     |
| --------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `json-gpui-core`      | Renderer-agnostic data layer. `Spec`, `Catalog`, `StateModel`, `$state`/`$cond`/`$template`/`$computed` evaluator, prompt generation, `PatchBatch`. **No GPUI dependency.** |
| `json-gpui`           | The GPUI renderer. `SpecView`, `Registry`, `RegistryBuilder::register::<Props, _>`, `RenderCx`, `ActionDispatcher`, per-element-id stateful cache.                          |
| `json-gpui-component` | Batteries-included pack wrapping `gpui-component` widgets behind typed `Props` structs. `standard_registry()` gives you the lot.                                            |

Three more crates are sketched in [`docs/IMPL.md`](docs/IMPL.md) but **not yet implemented**:
`json-gpui-stream` (tolerant streaming JSON → progressive `Spec` updates), `json-gpui-mcp` (MCP
server adapter), and `json-gpui-devtools` (in-window inspector).

## Quick start

```rust
use gpui::{Application, KeyBinding, WindowOptions, actions, prelude::*};
use gpui_component::Root;
use json_gpui::{Spec, SpecView};
use json_gpui_component::standard_registry;

actions!(demo, [Quit]);

const SPEC: &str = r##"
{
  "root": "card",
  "elements": {
    "card": {
      "type": "Card",
      "props": { "title": "Hello", "padding": "lg", "gap": "md" },
      "children": ["heading", "btn"]
    },
    "heading": { "type": "Heading", "props": { "text": "json-gpui", "level": "h1" } },
    "btn": { "type": "Button", "props": { "label": "Click me", "on_click": "ping" } }
  }
}
"##;

fn main() {
    Application::new().run(|cx| {
        gpui_component::init(cx);

        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.on_action(|_: &Quit, cx| cx.quit());

        let registry = standard_registry();
        let spec: Spec = serde_json::from_str(SPEC).unwrap();

        cx.spawn(async move |cx| {
            cx.open_window(WindowOptions::default(), |window, cx| {
                let view = cx.new(|cx| {
                    SpecView::new(spec, registry, window, cx)
                        .on_action(|name, params, _window, _cx| {
                            println!("[demo] action `{name}` with params {params}");
                        })
                });
                cx.new(|cx| Root::new(view.into(), window, cx))
            }).expect("failed to open window");
        }).detach();

        cx.activate(true);
    });
}
```

Run the included examples:

```bash
# Stateful form demo: Input, Switch, Slider, watchers, native toasts
cargo run -p hello

# Live LLM demo (requires ANTHROPIC_API_KEY)
cargo run -p chat
```

## Concepts

- **Spec** — flat `{ root, elements }` JSON tree. Element ids are stable string keys chosen by
  the spec author (or LLM); they're how the renderer keys per-element state across renders.
- **Catalog** — set of typed component and action definitions. Each `ComponentDef` carries a
  JSON Schema generated from its `Props` struct via `schemars` at registration time.
- **Registry** — the renderer-side pair of the catalog: a map from component name to render
  closure. Constructed via `RegistryBuilder::register::<Props, _>(name, description, render)`,
  which fills in both halves in one call.
- **State model** — a `serde_json::Value` held in an `Entity<StateModel>`, addressed via
  JSON Pointer. The `SpecView` observes it and re-renders on every mutation.
- **Actions** — string-named callbacks emitted by components. The host registers a single
  `ActionHandler` via `SpecView::on_action`; the built-in actions (`setState`, `notify`,
  `clearNotifications`) are intercepted by the renderer before reaching the host.

## What's in the standard pack

The standard pack (`json-gpui-component`) ships these components today:

| Group        | Components                                                                          |
| ------------ | ----------------------------------------------------------------------------------- |
| `layout`     | `Card`, `VStack`, `HStack`, `Spacer`, `Divider`                                     |
| `text`       | `Label`, `Heading`                                                                  |
| `button`     | `Button` (variants: default/primary/danger/success/warning/info/outline/ghost/link) |
| `alert`      | `Alert` (info / success / warning / error)                                          |
| `form`       | `Checkbox`, `Switch`, `Slider`                                                      |
| `input`      | `Input` (single- and multi-line)                                                    |
| `display`    | `Markdown`, `Progress`                                                              |
| `navigation` | `Tabs`                                                                              |

Each lives in its own module under `json_gpui_component::components` and registers itself onto a
shared `RegistryBuilder`. To fork or extend:

```rust
use json_gpui_component::standard_builder;

let registry = standard_builder()
    .register::<MyCustomProps, _>("MyCustom", "Description shown to the LLM", my_render)
    .build();
```

Re-registering an existing name overrides the default, so you can swap individual components
without re-implementing the rest.

## Dynamic prop expressions

Any prop value (or `visible` entry) can be a literal JSON value, or one of:

| Expression                                     | Meaning                                                                                      |
| ---------------------------------------------- | -------------------------------------------------------------------------------------------- |
| `{ "$state": "/path" }`                        | Read a value from the state model via JSON Pointer.                                          |
| `{ "$cond": ..., "$then": ..., "$else": ... }` | Pick a branch. Supports `eq`/`neq`/`gt`/`gte`/`lt`/`lte` shorthand objects on the condition. |
| `{ "$template": "Hi, ${/user/name}!" }`        | Interpolate state values into a string.                                                      |
| `{ "$computed": "fn_name", "args": {...} }`    | Invoke a host-registered pure function (registered via `SpecView::with_computed`).           |

Expressions resolve recursively, so a nested object containing a `$state` lookup is handled
correctly. Unbound `$state` reads resolve to `null`; the renderer scrubs `null`s out of the
resolved props object before deserializing into the typed `Props` struct, so missing state
falls through to `#[serde(default)]` rather than failing the whole element.

## Two-way state binding

Form components (`Input`, `Switch`, `Slider`, `Checkbox`) accept a `state_path` prop in
addition to their normal `value`/`checked` prop. When both are bound to the same JSON Pointer,
the component is fully two-way: every interaction writes through the built-in `setState`
action, and the next render reads it back via `$state`. No host wiring is required.

```json
{
  "type": "Input",
  "props": {
    "value": { "$state": "/form/name" },
    "state_path": "/form/name",
    "placeholder": "Your name"
  }
}
```

## Visibility and watchers

Each element accepts an optional `visible` array of expressions (the element renders only when
all are truthy) and an optional `watch` map keyed by JSON Pointer, dispatching a named action
when the watched value changes:

```json
{
  "type": "Slider",
  "props": {
    "min": 0,
    "max": 100,
    "value": { "$state": "/volume" },
    "state_path": "/volume"
  },
  "watch": {
    "/volume": {
      "action": "volume_changed",
      "params": { "v": { "$state": "/volume" } }
    }
  }
}
```

Watchers do not fire on initial render, only on subsequent changes. Dispatch is deferred to
the end of the current effect cycle, so a watcher can itself emit `setState` without causing
re-entrant renders.

## Built-in actions

Three action names are intercepted by the renderer before reaching the host's `ActionHandler`:

| Action               | What it does                                                                                                          |
| -------------------- | --------------------------------------------------------------------------------------------------------------------- |
| `setState`           | Writes `actionParams.value` to `actionParams.statePath`.                                                              |
| `notify`             | Pushes a native toast via `gpui-component`'s notification list. Params: `{ level, title?, message, autohide?, id? }`. |
| `clearNotifications` | Dismisses every active toast.                                                                                         |

This means a spec can pop toasts and mutate state with **zero** host-side wiring — useful both
for LLM-driven UIs and for keeping the spec self-contained.

## LLM prompt generation

Building a system prompt from a registry is a one-liner:

```rust
use json_gpui::core::prompt::{prompt, PromptOptions};

let system = prompt(registry.catalog(), &PromptOptions::default());
```

The output is plain Markdown enumerating every registered component (with description and
JSON Schema) and every registered action. See `examples/chat/src/system_prompt.rs` for a
real-world version with extra anti-prose / id-stability instructions on top.

## Action dispatch from custom components

Component renderers receive a `RenderCx<'_>` carrying a cheaply cloneable `ActionDispatcher`.
Capture it in event handlers:

```rust
use json_gpui::{RenderCx, RegistryBuilder};

fn render(props: &MyProps, cx: RenderCx<'_>, _window: &mut Window, _app: &mut App) -> AnyElement {
    let dispatcher = cx.dispatcher.clone();
    let id = cx.id.clone();
    Button::new(id)
        .label(props.label.clone())
        .on_click(move |_, window, app| dispatcher.emit("submit", window, app))
        .into_any_element()
}
```

The dispatcher closes over a `WeakEntity<SpecView>` and routes back through
`SpecView::dispatch_action`, so handlers always run with valid `&mut Window` and
`&mut Context<SpecView>` borrows.

## Stateful sub-entities

Components like `Input` and `Slider` need a long-lived GPUI `Entity<...State>` that survives
across renders. The `SpecView` owns a `StatefulCache` keyed by element id; renderers reach it
via `RenderCx::get_or_insert_state`:

```rust
let state: Entity<InputState> = cx
    .get_or_insert_state(window, app, |window, app| {
        app.new(|cx| InputState::new(window, cx).placeholder("Type here"))
    })
    .clone();
Input::new(&state).into_any_element()
```

Entries for element ids that disappear from the spec are evicted at the end of each render
pass, so changing the spec doesn't leak entities.

## Examples

- **`examples/hello`** — a stateful form (Input + Switch + Slider) bound to a shared state
  model, with a live Markdown view that mirrors the values, a watcher that pops native toasts
  on toggle, and a `Reset` button that mutates state directly. Demonstrates the full set of
  v0.2 features without an LLM in the loop.
- **`examples/chat`** — a live LLM demo. Sends user prompts to Anthropic's Messages API along
  with a system prompt enumerating the registered catalog, parses the assistant reply into a
  `Spec`, and hands the result to a long-lived `SpecView` that re-renders in place. Reuses
  the stateful cache across turns so element ids that survive a re-render keep their typing
  state.

## Roadmap

The following are sketched in [`docs/IMPL.md`](docs/IMPL.md) and considered the next phase of
work, in roughly this order:

- **Streaming compiler (`json-gpui-stream`)** — tolerant JSON parser that emits a `PatchBatch`
  per chunk so a `SpecView` can re-render progressively as an LLM streams. The `PatchBatch`
  ops and `SpecView::apply_patches` are already in place; only the parser is missing.
- **More components** — table, select/combobox, date picker, file picker, charts.
- **MCP adapter (`json-gpui-mcp`)** — expose a `SpecView` as an MCP server so hosts like
  Claude Desktop, Cursor, and Zed can drive it.
- **Devtools (`json-gpui-devtools`)** — in-window inspector for the spec tree, state model,
  and action log.

## Relationship to `json-render`

`json-gpui` deliberately mirrors the public concepts (catalog / registry / spec / actions /
state) of [`vercel-labs/json-render`][upstream] so specs and prompts are portable across
ecosystems. The implementation is independent and idiomatic Rust + GPUI; this is not a
binding.

[upstream]: https://github.com/vercel-labs/json-render

## License

Licensed under [Apache-2.0](LICENSE-APACHE), matching `gpui-component` and `json-render`.
