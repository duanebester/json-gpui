# `json-gpui` Implementation Plan

> **Status:** Pre-alpha. v0.1 scaffolding is in tree and the workspace builds
> green. This document is the durable reference for _why_ the crate is shaped
> the way it is, what's done, and what's coming next.

## 1. Vision

`json-gpui` is a Rust + [GPUI](https://gpui.rs) port of
[`vercel-labs/json-render`](https://github.com/vercel-labs/json-render):
a **Generative UI** framework where an LLM emits a JSON spec describing a
component tree, constrained to a catalog the host application defines, and
the framework renders it as a real native view.

The pitch is identical to upstream:

- **Guardrailed** — the model can only use components in your catalog.
- **Predictable** — JSON output is schema-validated against your registry.
- **Streamed** — partial specs render progressively as the model emits tokens.
- **Native** — the renderer is GPUI, not WebView. Output is a real
  `gpui-component` tree with full keyboard, focus, and animation behavior.

The killer feature for the GPUI ecosystem: **`gpui-component` is shadcn/ui in
Rust**. The pre-built component pack (`json-gpui-component`) is the
`@json-render/shadcn` equivalent — sitting right there, waiting to be wrapped.

## 2. Naming and crate layout

The published crate users normally depend on is **`json-gpui`**. The
workspace splits into focused crates so the data layer stays decoupled from
GPUI itself:

```
json-gpui/
├── Cargo.toml                # workspace root
├── README.md
├── LICENSE-APACHE
├── docs/
│   └── IMPL.md               # this document
├── crates/
│   ├── core/                 # json-gpui-core: spec, catalog, state, expr, prompt, patch
│   ├── render/               # json-gpui:      Registry, SpecView, RenderCx, ActionDispatcher
│   └── component/            # json-gpui-component: standard pack on top of gpui-component
└── examples/
    └── hello/                # minimal: render a hardcoded spec
```

**Naming rationale:**

- `json-gpui` mirrors `json-render` directly — instant recognition for anyone
  coming from the JS ecosystem.
- `gen-gpui` overlaps with "generated GPUI bindings" in people's heads.
- `gpui-spec` is a fine alternative if we ever want distance from upstream.
- The library import path is `use json_gpui::...`, which reads cleanly.

**Why three crates instead of one:**

- **Testing.** The expression evaluator, prompt generator, spec parser, state
  model, and patch logic can all be unit-tested without spinning up a GPUI
  app. The 53 passing tests in `json-gpui-core` validate this.
- **Headless tooling.** Codegen, validators, schema dumpers, MCP servers,
  fuzzers all live as `core`-only consumers. They never pay the `gpui`
  compile cost.
- **Compile times.** `gpui` is heavy. Small consumers of just the spec types
  shouldn't depend on it.
- **Mental clarity.** GPUI-isms (entities, windows, contexts) stay out of
  the JSON contract.

Future siblings (not yet scaffolded):

| Crate                | Purpose                                                   |
| -------------------- | --------------------------------------------------------- |
| `json-gpui-stream`   | Tolerant streaming JSON parser → progressive Spec.        |
| `json-gpui-mcp`      | MCP server adapter (Claude Desktop, Cursor, Zed).         |
| `json-gpui-devtools` | In-window inspector: spec tree, state editor, action log. |
| `json-gpui-codegen`  | Generate Rust component skeletons from a catalog.         |

## 3. Core concepts

The four upstream concepts translate almost 1:1 to GPUI:

| `json-render` (TS)               | `json-gpui` (Rust)                                          |
| -------------------------------- | ----------------------------------------------------------- |
| `defineCatalog(schema, {...})`   | `Catalog::builder().component(...).action(...).build()`     |
| `defineRegistry(catalog, {...})` | `RegistryBuilder::register::<Props, _>(name, desc, render)` |
| `{ root, elements }` JSON spec   | `Spec { root, elements }` (same shape)                      |
| `<Renderer spec={...} />`        | `SpecView::new(spec, registry, window, cx)`                 |
| Streaming `SpecStream` compiler  | `json-gpui-stream` (planned)                                |
| `catalog.prompt()`               | `json_gpui_core::prompt::prompt(&catalog, &options)`        |

### 3.1 Spec format (wire-compatible with upstream)

```json
{
  "root": "card-1",
  "elements": {
    "card-1": {
      "type": "Card",
      "props": { "title": "Hello" },
      "children": ["btn-1"]
    },
    "btn-1": {
      "type": "Button",
      "props": { "label": "Click me", "on_click": "submit" }
    }
  }
}
```

The flat `{ root, elements }` shape (rather than nested) is used because it:

- Survives streaming reorders — elements can arrive in any order.
- Supports incremental patching — mutate one entry without rewriting parents.
- Keys all stateful entities by stable string id (see §4.2).

### 3.2 The four primitives

- **Catalog** — set of `ComponentDef`s and `ActionDef`s. Each component carries
  a name, description, and JSON Schema for its props. The catalog is the
  source of truth for prompt generation.
- **Registry** — the renderer-side counterpart. Pairs each component name in
  the catalog with an actual GPUI render closure. Built and populated together
  via `register::<Props, _>(...)` so the schema and renderer can never drift
  apart.
- **State Model** — a `serde_json::Value` accessed via JSON Pointer. Held in
  an `Entity<StateModel>` observed by the view, so mutations from `setState`
  actions automatically trigger a re-render.
- **Action Dispatcher** — a cheaply cloneable handle that routes named
  actions emitted by components back to the host application via a
  `WeakEntity<SpecView>`.

### 3.3 Dynamic prop expressions

Any prop value can be a literal JSON value or one of:

- `{ "$state": "/path/to/value" }` — JSON Pointer read from the state model.
- `{ "$cond": <cond>, "$then": <value>, "$else": <value> }` — conditional;
  `cond` may be any expression that evaluates to a boolean, with shorthand
  for `eq`/`neq`/`gt`/`gte`/`lt`/`lte` against a `$state` value.
- `{ "$template": "Hello, ${/user/name}!" }` — string interpolation with
  nested JSON-pointer lookups.
- `{ "$computed": "fn_name", "args": { ... } }` — invoke a host-registered
  pure function.

Expressions are evaluated by `json_gpui_core::expr::Evaluator` against a
`StateModel` snapshot before the renderer sees them. Component renderers
receive _already-resolved_ props; they never need to know about the
expression syntax.

## 4. Architecture

### 4.1 Lifecycle

```
                 ┌──────────────────┐
   user prompt ──>      LLM         │
                 │                  │
   catalog ────> │  + system prompt │
                 │  describing      │
                 │  Spec format     │
                 └────────┬─────────┘
                          │ JSON Spec (whole or streamed)
                          ▼
                 ┌──────────────────┐
                 │  SpecView        │
                 │  (gpui::Render)  │
                 └────────┬─────────┘
                          │ for each Element:
                          │   1. evaluator resolves $state/$cond/$template
                          │   2. recursively render children
                          │   3. registry.renderer(type)(cx, window, app)
                          ▼
                 ┌──────────────────┐
                 │  AnyElement      │
                 │  (gpui-component │
                 │   widget tree)   │
                 └──────────────────┘
                          │
                          │ user input
                          ▼
                 ┌──────────────────┐
                 │ ActionDispatcher │
                 │   ↓              │
                 │ SpecView.dispatch│
                 │   ↓              │
                 │ setState OR host │
                 │   handler        │
                 └────────┬─────────┘
                          │
                          ▼ cx.notify() ⇒ next render
```

### 4.2 The renderer signature

The single most important type in the renderer crate:

```
pub type ComponentRenderer = Arc<
    dyn Fn(RenderCx<'_>, &mut Window, &mut App) -> AnyElement
        + Send + Sync + 'static
>;
```

`RenderCx` carries the resolved props, already-rendered children, the action
dispatcher, and a state snapshot. Component renderers deserialize
`cx.props` into their typed `Props` struct, build a `gpui-component` widget,
and return an `AnyElement`.

Why this shape:

- **One signature for every component**, regardless of `Props` shape.
  Heterogeneous registries are the whole point — the catalog can hold
  hundreds of distinct prop types behind a homogeneous map.
- **`AnyElement` is the lingua franca.** `gpui-component`'s `Card`, `Button`,
  `VStack` all flow through `AnyElement::into_any_element()`, which is the
  only thing that lets them sit in the same `Vec<AnyElement>` of children.
- **`Send + Sync + 'static`** matches GPUI's expectations for things stored
  in shared state and gives us trivial `Arc`-based sharing.

**Null-prop scrubbing.** Before the typed-prop deserializer runs,
`RegistryBuilder::register` recursively strips `null` values out of the
resolved props object. This matches React/upstream-`json-render`
semantics: a prop whose dynamic expression resolves to `null` (the most
common cause: `{ "$state": "/path" }` against an unbound path) is
treated as **absent**, letting `#[serde(default)]` fields fall back to
their default rather than failing the whole element with `invalid type:
null, expected …`. The scrub recurses into nested objects so dynamic
expressions buried inside structured props get the same treatment;
arrays preserve their length so positional deserialization isn't
silently re-indexed. Without this, LLM-emitted specs that bind a static
text or boolean prop through `$state` produce a wall of red error boxes
the moment the user wires up an unpopulated path. See §6.10 for the
design rationale; components that genuinely want to observe a literal
`null` should use `register_raw` and inspect the raw `Value`.

### 4.3 Stable element ids

Element ids are stable string keys chosen by the spec author (or LLM). They
are the **only** thing the renderer keys per-element state on:

- Stateful sub-entities (`InputState`, `SelectState`, etc., in v0.2) are
  stashed in a `HashMap<ElementId, Box<dyn Any>>`.
- `gpui-component` widget ids are derived from element ids (e.g.
  `format!("json-gpui-btn-{}", cx.id)`), so focus, hover, and animation
  state survive across renders.
- Devtools correlate spec entries with rendered elements by id.

This is the same approach React uses for reconciliation keys — the LLM is
expected to reuse ids when it wants the same logical element to persist
across spec updates.

### 4.4 Action dispatch (GPUI-native)

A subtle but important design point: GPUI event handlers receive
`&mut Window` and `&mut App`, and the only safe way to mutate the owning
view from inside an event handler is via `WeakEntity::update`.

The renderer-agnostic `EmitterHandle` in `json-gpui-core` is `Send + Sync`
and suitable for headless tooling, but it can't dispatch into a GPUI view
because it doesn't have a `Window` or `App`.

So the renderer crate ships a separate `ActionDispatcher`:

```
#[derive(Clone)]
pub struct ActionDispatcher {
    view: WeakEntity<SpecView>,
}

impl ActionDispatcher {
    pub fn emit(&self, name: &str, window: &mut Window, app: &mut App);
    pub fn emit_with(&self, name: &str, params: &Value, window: &mut Window, app: &mut App);
}
```

Captured into event-handler closures cheaply. Routes through
`SpecView::dispatch_action`, which:

1. Intercepts a small fixed set of **built-in actions** and handles them
   directly inside the renderer:
   - `setState` — mutates the [`StateModel`] (cause-and-effect with
     `cx.notify()` re-rendering).
   - `notify` — pushes a toast onto the host window's notification list
     via `gpui_component::WindowExt::push_notification`. Params are
     [`NotifyParams`](json_gpui_core::action::NotifyParams):
     `{ level, title?, message, autohide?, id? }`. Unparseable params or
     an empty `message` are silently dropped rather than surfaced as
     error toasts (specs are LLM-emitted; a runtime crash on every
     malformed action is worse than a missing notification).
   - `clearNotifications` — dismisses every active toast via
     `WindowExt::clear_notifications`. Takes no params.
2. Forwards everything else to a host-supplied `ActionHandler` registered
   via `SpecView::on_action`.

This keeps the host's wiring minimal — for chat-driven UIs that only
need state mutation and toasts, a `SpecView` with no `on_action`
handler at all is sufficient. See §6.11 for why these specific names
are intercepted rather than left to the host.

### 4.5 Overlay layers are pulled into `SpecView::render`

A non-obvious detail of `gpui-component`: `Root::render` itself does
**not** draw the sheet, dialog, or notification overlays. The first-
level view inside the `Root` is responsible for calling each layer's
render function and including the result as a child:

```
let sheet_layer = Root::render_sheet_layer(window, cx);
let dialog_layer = Root::render_dialog_layer(window, cx);
let notification_layer = Root::render_notification_layer(window, cx);

div()
    .size_full()
    .child(body)
    .children(sheet_layer)
    .children(dialog_layer)
    .children(notification_layer)
```

`StoryRoot` and `StoryWorkspace` in the `gpui-component` repo both do
this verbatim. `SpecView::render` does it too — without those three
`children(...)` calls, `window.push_notification(...)` succeeds (the
toast is pushed onto `Root.notification`'s list) but is never drawn.

This is wired into the renderer rather than left to host code so:

- Hosts can build a `SpecView` and drop it inside a `Root` with no
  extra ceremony — every spec view gets working toasts, dialogs, and
  sheets out of the box.
- Future built-in actions that target overlays (`alert`, sheet
  open/close — see §6.11) land on a surface that already exists.
- The "`notify` doesn't show anything" failure mode this guards
  against is silent: nothing logs, nothing panics, the toast just
  never appears. Putting the wiring in one place removes the trap.

The cost is two unconditional `Root::render_*_layer` calls per render
even for windows that never raise a toast. In practice these are
cheap (each returns an `Option<AnyElement>` that resolves to `None`
when the corresponding list is empty) and the cost is dwarfed by the
spec walk itself.

### 4.6 State as an Entity

`SpecView` holds `state: Entity<StateModel>` and registers an `observe`
callback in its constructor:

```
cx.observe(&state, |_, _, cx| cx.notify()).detach();
```

This is what makes `setState` "magically" trigger re-renders without the
host wiring observers manually. `$state` reads happen against the entity's
snapshot before each render, so the entire reactivity story is:

```
emit("setState", { statePath, value })
    → SpecView.dispatch_action
    → state.update(|s, cx| { s.set(...); cx.notify() })
    → observe callback fires
    → SpecView re-renders
    → evaluator picks up new value via $state
```

## 5. What's built

`v0.1` shipped the foundation (data layer, renderer, action dispatch,
9-component standard pack), `v0.2` filled in the reactive stack
(stateful caching, visibility, watchers) plus four new component
families, `v0.3` shipped the live LLM demo plus the registry-
boundary null-prop scrub it surfaced, and `v0.4` added built-in
`notify` / `clearNotifications` actions so specs can raise native
toasts without any host wiring. The whole workspace compiles green
and has 101 passing unit tests across `json-gpui-core` (57,
including the v0.4 `NotifyParams` round-trip suite), `json-gpui`
(12, including the `scrub_nulls` suite), `json-gpui-component`
(19 prop round-trip), and the `chat` example binary (13: spec
extractor + system prompt).

Everything in this section is in tree.

### v0.1 — `json-gpui-core`

| Module    | Status | Notes                                                                                                                                                                                |
| --------- | ------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `spec`    | ✅     | `Spec`, `Element`, `WatchHandler`, `ElementId`. Tests cover deserialize, defaults, builder.                                                                                          |
| `catalog` | ✅     | `Catalog`, `CatalogBuilder`, `ComponentDef`, `ActionDef`. Schema stored as `serde_json::Value` so the core stays decoupled from `schemars`.                                          |
| `state`   | ✅     | `StateModel` with hand-rolled RFC 6901 pointer parser (no `jsonptr` dep), supports get/set/remove with auto-promotion of intermediate objects.                                       |
| `expr`    | ✅     | Full evaluator: `$state`, `$cond` (with eq/neq/gt/gte/lt/lte), `$template`, `$computed`. Truthy rules, comparison rules, diagnostic reports.                                         |
| `action`  | ✅     | `ActionEmitter` trait, `EmitterHandle`, `NoopEmitter`, `SET_STATE_ACTION`, `SetStateParams`, plus v0.4 `NOTIFY_ACTION`, `CLEAR_NOTIFICATIONS_ACTION`, `NotifyLevel`, `NotifyParams`. |
| `prompt`  | ✅     | `prompt(&catalog, &options)` produces Markdown-flavored system prompt. Deterministic ordering via `BTreeMap`.                                                                        |
| `patch`   | ✅     | `PatchOp` (set_root / upsert / remove / set_props / set_children), `PatchBatch`. Tolerant of missing ids. Wire-format stable.                                                        |
| `error`   | ✅     | Shared `Error` and `Result` aliases.                                                                                                                                                 |

### v0.1 — `json-gpui` (renderer)

| Module     | Status        | Notes                                                                                                                                                                                                                                                                                                                                                                 |
| ---------- | ------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `context`  | ✅            | `RenderCx<'a>`, `ActionDispatcher`, convenience helpers (`emit`, `take_children`, `first_child`).                                                                                                                                                                                                                                                                     |
| `registry` | ✅ (extended) | `Registry`, `RegistryBuilder`, `register::<P, _>` (typed), `register_raw` (untyped escape hatch), props-error fallback rendering. **Recursively scrubs `null` values from resolved props before typed deserialization** (see §4.2 / §6.10) so unbound `$state` reads behave like missing props. 12 unit tests including an end-to-end `Switch`-style null-prop repro. |
| `renderer` | ✅            | `SpecView` with state observation, computed-fn registration, action handler hook, eval-report sink, and `apply_patches` for streaming. v0.4: also intercepts the built-in `notify` and `clearNotifications` actions and routes them through `WindowExt::push_notification` / `clear_notifications`.                                                                   |

### v0.2 — renderer additions

| Module     | Status        | Notes                                                                                                                                                                                                                                                                                                               |
| ---------- | ------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `cache`    | ✅            | `StatefulCache` keyed by `ElementId`. `Box<dyn Any>` storage with `TypeId` checking; `retain` evicts ids that disappear from the spec. 5 unit tests.                                                                                                                                                                |
| `context`  | ✅ (extended) | `StateCache<'a>` borrow exposed on `RenderCx`; `RenderCx::get_or_insert_state::<T, _>(window, app, init)` returns `&mut T` so renderers can stash a `gpui::Entity<...State>` plus an associated `Subscription`.                                                                                                     |
| `renderer` | ✅ (extended) | `SpecView` now drives the cache, evaluates `Element::visible` (any falsy → empty subtree), and tracks per-`(id, path)` watcher snapshots. Watcher dispatch is deferred via `Window::defer` so `setState` from a watcher doesn't re-enter rendering. `cache_len()` and `clear_cache()` exposed for tests / devtools. |

### v0.1 — `json-gpui-component` (standard pack)

| Component | File                   | Notes                                                                   |
| --------- | ---------------------- | ----------------------------------------------------------------------- |
| `Label`   | `components/text.rs`   | Static text via `gpui_component::label::Label`.                         |
| `Heading` | `components/text.rs`   | h1–h6 with theme-driven colors.                                         |
| `Button`  | `components/button.rs` | All 9 `ButtonVariants` + 4 sizes + disabled/loading, `on_click` action. |
| `Alert`   | `components/alert.rs`  | info/success/warning/error with optional title.                         |
| `Card`    | `components/layout.rs` | Bordered container with title + padding/gap.                            |
| `VStack`  | `components/layout.rs` | Vertical flex with align/justify/gap/padding.                           |
| `HStack`  | `components/layout.rs` | Horizontal flex.                                                        |
| `Spacer`  | `components/layout.rs` | `flex_1` filler for stack alignment.                                    |
| `Divider` | `components/layout.rs` | Theme-colored horizontal rule.                                          |

### v0.2 — `json-gpui-component` additions

| Component  | File                       | Notes                                                                                                                                                                                                                                   |
| ---------- | -------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `Checkbox` | `components/form.rs`       | Stateless. `state_path` two-way bind + optional `on_change`.                                                                                                                                                                            |
| `Switch`   | `components/form.rs`       | Same contract as `Checkbox`, pill affordance.                                                                                                                                                                                           |
| `Slider`   | `components/form.rs`       | **Stateful** — caches `Entity<SliderState>` plus a `Subscription` on `SliderEvent::Change`. Bound to state via `state_path`.                                                                                                            |
| `Input`    | `components/input.rs`      | **Stateful** — caches `Entity<InputState>` plus a window-scoped `Subscription` on `InputEvent`. Single- and multi-line modes, `placeholder`/`value` controlled-input semantics, `on_submit` for Enter, `cleanable`/`disabled`/`masked`. |
| `Markdown` | `components/display.rs`    | Wraps `gpui_component::text::TextView::markdown`. Stateless, theme-aware.                                                                                                                                                               |
| `Progress` | `components/display.rs`    | Wraps `gpui_component::progress::Progress`. `value` 0–100. `loading`/`size` props parsed for forward-compat but inert pending an upstream API bump.                                                                                     |
| `Tabs`     | `components/navigation.rs` | Tab bar + single visible panel. Variants `tab`/`pill`/`segmented`/`underline`. `selected_index` + `state_path` for controlled selection.                                                                                                |

Plus `standard_registry()` and `standard_builder()` entry points
(unchanged) and per-group `register` functions (`form::register`,
`input::register`, `display::register`, `navigation::register`) for
fine-grained composition.

### `examples/hello`

Originally a Card → Heading + Label + HStack(Button × 2) smoke test;
v0.2 expanded it into a working form demo that exercises all the new
reactive features:

- A name `Input` two-way-bound to `/form/name` with `on_submit` wired
  to a host action.
- A `Switch` two-way-bound to `/form/notify`, with a sibling `Label`
  whose text is a `$cond` over the same path.
- A `Slider` two-way-bound to `/form/volume`, with a sibling `Label`
  using `$template` interpolation, plus a `watch` on the same path
  that fires a `volume_watch` host action on every change.
- A `Markdown` block hidden via the `visible` array until the user
  enters a name, then rendered with the live state values templated
  into the source string.
- A `Reset` button whose host handler reaches into the
  `Entity<StateModel>` directly to demonstrate host-driven mutation
  alongside the in-spec `setState` flow.
- A watcher on `/form/notify` that fires the built-in `notify`
  action with a `$cond`-driven message so toggling the switch
  raises a real toast — entirely from the spec, with zero host
  wiring. The same toast carries a stable `id` so repeated toggles
  replace the previous notification rather than stacking.
- A `Clear toasts` button wired to `clearNotifications` to
  demonstrate the second built-in action in isolation.

### `examples/chat`

The live LLM demo described in §7.4. Single binary, no new workspace
crates beyond `smol`/`smolhttp` pulled in at the example level.

- `anthropic.rs` — minimal blocking client over `smolhttp`. One
  `send_blocking(Request<'_>) -> AnthropicReply` entry point;
  concatenates every `text` content block in the assistant response
  and ignores the rest. No streaming, no tool calls, no documents.
- `spec_extractor.rs` — three-tier recovery (`extract`): direct
  parse → fence-strip → brace-walk, preserving every step's error
  for diagnostics. The brace-walk tracks JSON string state so
  literal `{`/`}` inside strings don't unbalance the scan.
  `extract_strict` is also exposed for prompt-iteration sessions
  where silently rescuing prose hides bugs. 10 unit tests cover the
  expected failure modes (fences with/without language tags,
  unterminated fences, prose preamble/postamble, escaped quotes
  inside strings).
- `system_prompt.rs` — `build(&Registry) -> String`. Wraps
  `prompt::prompt(catalog, { include_overview: false, .. })` with a
  strict header (one JSON object only, first char `{`, last char
  `}`, reuse element ids when editing) and a footer that restates
  the most-violated rules after the schema dump pushes the header
  out of the model's working memory. 3 unit tests verify every
  registered component appears in the output and the generic
  overview is suppressed.
- `main.rs` — `ChatView` with a long-lived `SpecView` constructed
  once and mutated via `set_spec` on every reply, so the v0.2
  stateful cache survives between turns. Submit handler runs the
  blocking client through `smol::unblock` from a `cx.spawn_in`
  task, displays a `Status::Sending` spinner while in flight, and
  surfaces parse/network errors via a banner without disturbing the
  last-good rendered spec. The prompt textarea is `auto_grow`
  multi-line, so plain <kbd>Enter</kbd> inserts a newline and
  <kbd>Cmd+Enter</kbd> (<kbd>Ctrl+Enter</kbd> on Linux/Windows)
  submits — matches the `gpui-component` secondary-confirm
  convention so multi-paragraph prompts compose naturally.

## 6. Design decisions worth remembering

These are the calls that shaped the v0.1 scaffolding. Re-litigating them
later costs days; documenting them costs minutes.

### 6.1 Element ids are author-chosen strings

Don't generate them, don't reuse React's reconciliation tricks. The model
emits ids, the renderer trusts them, and all stateful entities key off them.
This matches upstream and keeps the spec stable across re-renders.

### 6.2 Props live as `serde_json::Value` at the boundary

Each renderer deserializes its own typed `Props` struct via
`serde_json::from_value`. Don't try to be clever with a `Props<T>`
parameter on the registry trait — the registry would lose its homogeneity
and you couldn't store heterogeneous components in one map.

The `RegistryBuilder::register::<P, _>(...)` helper does the deserialize for
you and falls back to a visible error element on failure, so this boundary
is the only place that ever touches raw `Value`. It is also where
null-scrubbing happens (see §6.10) — keeping that transformation here,
rather than in the evaluator or in each component, means there is exactly
one place in the codebase where "raw evaluated JSON" becomes "typed
`Props`", and exactly one place where the absent-vs-null contract is
enforced.

### 6.3 Schemas are `serde_json::Value`, not `schemars::RootSchema`

`json-gpui-core` stays decoupled from `schemars`. The renderer crate
generates schemas via `schemars::schema_for!(P)` and serializes them down
to a plain `Value` before storing in the catalog.

This means the core crate is `schemars`-free (and `jsonptr`-free, which
matters because that crate's API churns).

### 6.4 State lives in one `Entity<StateModel>` per `SpecView`

Not scattered across components. `$state` reads it, `setState` mutates it,
`cx.notify()` re-renders. This is how upstream gets reactivity for free,
and it works the same in GPUI thanks to `cx.observe`.

### 6.5 Schema generation must be automatic

If registering a component required hand-writing JSON Schema, people
wouldn't do it and the catalog prompt would drift from reality. The
`register::<P, _>(...)` helper requires `P: JsonSchema` so schema
generation is mandatory and free.

### 6.6 `ActionDispatcher` is GPUI-native, separate from `EmitterHandle`

GPUI event handlers can't safely close over an `App` or a strong `Entity`.
They get one passed in. So the dispatcher is `Clone + WeakEntity<SpecView>`
and requires `Window`/`App` arguments at emit time, not capture time. The
core crate's `EmitterHandle` is for headless tooling only.

### 6.7 License: Apache-2.0

Matches `gpui-component` and the upstream `json-render`. Don't pick MIT and
create downstream friction.

### 6.8 Edition 2024, MSRV 1.85

GPUI/Zed targets edition 2024. Workspace uses it consistently. The
`#![deny(rust_2018_idioms)]` lint was tried and removed from the renderer
crate because GPUI's `Context<T>` trips it (hidden lifetime in generic).

### 6.9 No `mod.rs` files

Per Zed convention, modules use `crates/foo/src/foo.rs` rather than
`crates/foo/src/lib.rs` + `mod.rs`. Cargo `[lib] path = "..."` overrides
the default.

### 6.10 `null` props are scrubbed at the registry boundary, not handled per-component

LLM-generated specs routinely bind static props through `$state`
expressions whose target path the host hasn't populated. The evaluator
honestly returns `null` for those reads, which is then poison for any
typed `Props` field that isn't `Option<T>`: `serde_json` rejects with
`invalid type: null, expected a boolean` (or string, or number, …) and
the whole element renders as a red error box. The first user-visible
failure of this kind in `examples/chat` produced four error boxes inside
a single card, on a `Switch.checked` field that was statically `false`
in every meaningful sense.

The fix lives in exactly one place: `RegistryBuilder::register` recurses
into the resolved props object and removes any key whose value is
`null` before handing the bag to `serde_json::from_value::<P>`. Combined
with `#[serde(default)]` on optional fields, this means an unbound
`$state` read is functionally indistinguishable from a missing prop —
which is the upstream-`json-render` / React semantic.

Why this is the right enforcement point:

- **One place, all components.** Every typed component registered via
  `RegistryBuilder::register` inherits the behavior automatically.
  New components don't have to remember any dance.
- **Components stay honest about their contracts.** A `Switch` has a
  `checked: bool` field, not `checked: Option<bool>` that gets unwrapped
  on every render. A `Label` has `text: String`, not `Option<String>`.
  The wire format may carry `null`; the typed contract does not.
- **Recursion handles structured props.** A model-emitted
  `{ "colors": { "primary": { "$state": "/x" } } }` scrubs cleanly when
  `/x` is unbound — the `colors` object is left in place but the null
  key inside it is dropped, so any `Option<Colors>` field defaults to
  `None` rather than failing.
- **Arrays preserve length.** Positional `null` entries are kept (so
  tuple-shaped configs aren't silently re-indexed); only nested objects
  inside arrays get their null keys dropped. The typed deserializer can
  still loudly reject a positional null when it matters.
- **Top-level null is left alone.** A whole-prop-bag of `null` is a
  genuine bug; surfacing it via the standard parse-error fallback is
  the correct behavior.

Components that need to observe a literal `null` value (none today, but
the door is open) should use `RegistryBuilder::register_raw` and inspect
the raw `serde_json::Value` themselves. The scrub is not part of the
public contract for `register_raw`.

### 6.11 Built-in actions intercept inside the renderer, not at the host boundary

`setState` was the original built-in: an action name reserved by the
renderer so a spec author could mutate state without the host
registering anything. v0.4 added two more — `notify` and
`clearNotifications` — using the same interception pattern. The
shape is now general enough to articulate as a rule:

> An action is a built-in if and only if it is a side effect on
> infrastructure the renderer already owns (the `StateModel` entity,
> the host `Window`'s notification list) and has no reasonable
> host-specific interpretation.

`setState` qualifies because the `Entity<StateModel>` lives inside the
`SpecView` and there is exactly one correct thing to do with the
params. `notify` and `clearNotifications` qualify because
`gpui_component::WindowExt` is already a transitive dependency of
the renderer crate (we depend on `gpui-component` for the rendered
output anyway), the `Notification` type and `Root`-managed list are
unambiguous targets, and "show a toast" is the most-requested
chat-driven side effect by a wide margin.

What this rule excludes:

- **`alert` / dialog actions** — modal dialogs _do_ live on `Root`,
  but the meaningful params are themselves action names (`on_ok`,
  `on_cancel`) that re-enter `dispatch_action`, and there are real
  design choices around variant labelling, button order, and
  dismissal semantics. These belong in a future built-in or a
  host-supplied helper, not the v0.4 cut.
- **`navigate`, `open_url`, `copy_to_clipboard`** — every host has a
  different idea of what these mean. Routing them through the
  host's `ActionHandler` is the correct boundary.
- **`fetch` or any HTTP-style action** — depends on auth, base URL,
  retry policy. Host concern.

What this rule includes (deferred but in scope):

- **Sheet open/close** — `WindowExt::open_sheet` is on the same
  surface as `push_notification` and has no host-specific
  interpretation when paired with a spec-emitted child element id.
  Likely a v0.5 addition once we have a `Sheet` component and a
  cleaner way to embed sub-specs.
- **Focus management** — `focus(elementId)` to programmatically
  move keyboard focus to a stateful element. Same justification:
  the renderer already owns the `ElementId` → `Entity<...State>`
  mapping via the stateful cache.

Implementation note. Built-in interception happens at the top of
`SpecView::dispatch_action`, before the host handler runs:

```
match name {
    SET_STATE_ACTION       => self.apply_set_state(params, cx),
    NOTIFY_ACTION          => self.apply_notify(params, window, cx),
    CLEAR_NOTIFICATIONS_ACTION => self.apply_clear_notifications(window, cx),
    _ => if let Some(h) = self.action_handler.clone() { h(name, params, window, cx) },
}
```

A host that wants to override a built-in (replace `notify` with a
custom toast pipeline, say) can do so today only by re-emitting under
a different name in their own handler. If overriding becomes a
recurring need, the right move is a `SpecView::override_builtin(name, handler)`
hook rather than reordering the match. None of `setState`, `notify`,
or `clearNotifications` have so far surfaced demand for that.

## 7. What's deferred

> v0.2 landed §7.1, §7.2, and §7.3. v0.3 landed §7.4 (the live LLM
> demo, plus the null-scrub fix surfaced by it; see §6.10). v0.4
> landed built-in `notify` / `clearNotifications` actions (see §4.4
> and §6.11). The remaining sections describe the next milestones;
> they are kept here verbatim from the earlier plans.

These are scoped _out_ of v0.1 deliberately so the foundation ships. Each
has a known design landing point.

### 7.1 Stateful component caching — ✅ shipped in v0.2

Implemented as `crates/render/src/cache.rs::StatefulCache`. Storage is
`HashMap<ElementId, Entry { type_id, value: Box<dyn Any> }>` (no
`Send + Sync` bound — entries live on the foreground thread alongside
the rest of GPUI). `RenderCx::get_or_insert_state::<T, _>(window, app, init)`
returns `&mut T` so renderers can stash an `Entity<...State>` plus an
associated `Subscription` together; the borrow is released before the
next sibling renders. Per-render eviction in
`SpecView::evict_stale_cache` drops entries whose ids no longer appear
in the spec, mirroring React's effect cleanup on unmount.

Two stateful renderers ship with v0.2: `Input` (caches `InputState` and
its `InputEvent` subscription) and `Slider` (caches `SliderState` and
its `SliderEvent::Change` subscription). `Select` and `Tree` were
explicitly deferred — see §7.7.

### 7.2 Visibility short-circuiting — ✅ shipped in v0.2

Implemented as a five-line block at the top of
`SpecView::render_element`: every entry in `Element::visible` is run
through the same `Evaluator` used for prop resolution; if any is falsy
the element renders as an empty `div()` and its children are never
visited. Stateful sub-entities for hidden subtrees stay in the cache so
toggling visibility is cheap.

### 7.3 Watcher dispatch — ✅ shipped in v0.2

Implemented as `SpecView::process_watchers`, called from `Render::render`
after the spec walk and cache eviction settle. The view holds
`last_observed: HashMap<(ElementId, String), Value>`; after each render
we compare current state at each watched path against the snapshot and:

1. On first observation of a new key, record without dispatching
   (matches upstream's "watchers don't fire on initial render"
   semantic).
2. On a real change, update the snapshot **before** dispatch so a
   watcher whose action mutates its own watched path doesn't loop.
3. Dispatch the action via `Window::defer` so it runs after the current
   effect cycle settles, avoiding re-entrant renders.

`evict_stale_watch_snapshots` keeps the map bounded across streaming
patch sequences.

### 7.4 Live LLM demo (`examples/chat`) — ✅ shipped

Implemented as `examples/chat/`, a single binary with no new
workspace crates. The demo is deliberately scoped to **full-spec
round-trips only**: send a prompt, wait for a complete response,
parse it into a `Spec`, hand it to `SpecView::set_spec`. No
streaming, no partial parsing, no NDJSON. Streaming becomes additive
polish in §7.5 now that the end-to-end shape is proven against a
real model.

What landed:

| Piece                                | Where                                 |
| ------------------------------------ | ------------------------------------- |
| Anthropic blocking client            | `examples/chat/src/anthropic.rs`      |
| Spec extractor (3-tier recovery)     | `examples/chat/src/spec_extractor.rs` |
| `ChatView` (input, send, status)     | `examples/chat/src/main.rs`           |
| System prompt over `Catalog::prompt` | `examples/chat/src/system_prompt.rs`  |

Notable design points that survived contact with reality:

- **Blocking HTTP via `smol::unblock`.** The Anthropic client is
  synchronous `smolhttp`, called from a `cx.spawn_in` task. Stays on
  `smol`; no tokio dependency leaked into the workspace.
- **`SpecView` is reused across submits.** Constructed once, mutated
  via `set_spec` on every reply, so the v0.2 stateful cache survives
  between turns and any input/slider state the prior spec set up
  persists if the new spec keeps the same ids.
- **Three-tier extractor.** `extract` runs whole-body parse →
  fence-strip → brace-walk, preserving each step's error so a total
  failure surfaces actionable diagnostics. The brace-walk tracks
  string state so `{`/`}` inside JSON string literals doesn't
  unbalance the scan. `extract_strict` is also exposed for
  prompt-iteration sessions where silently rescuing prose is
  undesirable — addresses the "strict vs. tolerant" open question
  (we shipped both, behind separate functions rather than a flag).
- **System prompt suppresses the generic overview.** Our
  custom header already covers the spec shape; running
  `prompt::prompt` with `include_overview: false` avoids saying it
  twice. The header explicitly demands "first character `{`, last
  character `}`" and tells the model to reuse element ids when
  editing, which keeps cached state alive across turns.
- **Full conversation history is sent on every request.** No
  separate "previous spec" hint — the model edits by re-emitting a
  complete spec. This is the simplest contract that works; adding a
  `tool_use` mode that surfaces the diff would be a v0.3 polish.
- **Null-prop scrubbing landed as a demo-discovered fix.** The first
  social-media-card prompt produced a card full of `[Label props
error: invalid type: null, expected a string]` boxes: Sonnet had
  bound static text and `Switch.checked` through `{ "$state": "/x" }`
  expressions whose target paths the host doesn't populate. Rather
  than wrapping every typed prop in `Option<T>`, the fix lives at the
  registry boundary — `RegistryBuilder::register` now recursively
  strips `null` values from the resolved props object before typed
  deserialization, so unbound `$state` reads behave like missing
  props and `#[serde(default)]` does the rest. See §4.2 and §6.10
  for the full rationale; the chat demo's system prompt also
  explicitly tells the model to use plain string literals for static
  display text, cutting the rate of unbound bindings at the source.

**Out of scope for §7.4 (still):** streaming, multi-turn editing
beyond replay-the-history, tool-call mode, NDJSON wire compat,
`MixedStreamParser`. All of those layer on top without changing the
shape established here.

**Why full-spec first (retrospective).** Everything architecturally
interesting (the cache, watchers, visibility, two-way binding, action
dispatch) is already exercised by `set_spec`. Building the demo against
the real Anthropic API shook out the parts that hadn't been validated
yet — system prompt quality, catalog wording, model reliability at
emitting the schema, error ergonomics — without committing to a
streaming compiler API before knowing what models actually emit in
practice. Sonnet 4.5 with the strict header almost always hits the
direct-parse path; the fence-strip and brace-walk fallbacks fire rarely
enough that we can defer streaming until §7.5 without the demo feeling
broken.

### 7.5 Streaming compiler (`json-gpui-stream`)

Once §7.4 proves the end-to-end loop, streaming becomes pure UX polish:
the spec assembles in front of the user instead of appearing after a
spinner. The renderer side is already done — `SpecView::set_spec`
handles arbitrary re-renders cheaply because of the cache.

Two layers, in order:

1. **Tolerant parser** — accumulate text deltas into a `String`, run
   `partial_json_fixer::fix_json` on each delta, attempt
   `serde_json::from_str::<Spec>`, yield the new `Spec` if the parse
   advanced. This is the same approach Zed uses for streaming tool
   call inputs (`fix_streamed_json` in `language_model_core::util`).
   Roughly 50 lines plus tests.
2. **Patch synthesis** — diff successive snapshots and emit
   `PatchBatch` sequences. The `PatchOp` types in
   `json-gpui-core::patch` are already the target wire format, and
   `SpecView::apply_patches` already consumes them. This is a perf
   optimization for large specs — `set_spec` works fine until
   profiling says otherwise.

A streaming Anthropic client (SSE over `smol`-compatible HTTP) lands
alongside the parser. Anthropic's `content_block_delta` events with
`text_delta` contents drive the compiler directly. Switch to
`input_json_delta` from a tool call if raw text proves unreliable.

**Wire compatibility with upstream `json-render`.** Upstream's
`SpecStream` is RFC 6902 NDJSON over the spec object, not partial-JSON
parsing — a different design. Wire-compat with `@json-render/yaml` and
the AI SDK transform would mean adding a separate
`core::json_patch` module (RFC 6902 over `Spec`) plus an NDJSON
decoder. Worth doing before v1.0 if the ecosystem story matters; not
required for the demo.

### 7.6 MCP adapter (`json-gpui-mcp`)

Wraps a `Catalog` + `Registry` as an MCP server so Claude Desktop, Cursor,
and Zed's agent panel can drive the UI directly. Mirrors `@json-render/mcp`.
Architecturally: a thin shim that exposes the catalog as MCP tools and
ferries spec deltas back over the protocol.

### 7.7 Devtools (`json-gpui-devtools`)

A `View` that renders a side panel showing:

- Spec tree (collapsible, with element-type icons).
- Live state model JSON view (editable in dev).
- Action log (every `dispatch_action` call, timestamped).
- Stream log (every `apply_patches` call).
- Catalog browser (searchable component reference with prop schemas).

`SpecView` already exposes `on_eval_report` hooks for the diagnostic feed
and `apply_patches` is observable for the stream tap. Plumbing exists.

### 7.8 More components

The v0.1 pack was deliberately tiny; v0.2 added the most-requested
form, display, and navigation primitives. The remaining aspirational
list (✅ = shipped, items without a checkmark are deferred):

- **Forms:** ✅ `Input` (single + multi-line), ✅ `Checkbox`,
  ✅ `Switch`, ✅ `Slider`. Still deferred: `Textarea` (currently
  folded into `Input` via `multiline: true` — split if a separate
  type proves useful), `Select`, `Radio`, `DatePicker`, `OtpInput`.
- **Display:** ✅ `Markdown`, ✅ `Progress`. Still deferred:
  `Table`, `Chart`, `Tag`, `Badge`, `Avatar`, `Skeleton`, `Spinner`.
- **Navigation:** ✅ `Tabs`. Still deferred: `Breadcrumb`,
  `Pagination`, `Sidebar`, `Sheet`.
- **Overlays:** `Dialog`, `Popover`, `Tooltip`, `HoverCard`,
  `Notification`. (All deferred — `Dialog` was on the v0.2 wish list
  but its modality story interacts with `Root` in ways that deserve
  their own milestone.)
- **Containers:** `Accordion`, `Collapsible`, `GroupBox`,
  `DescriptionList`. (All deferred.)
- **Composite:** `Form` (mirrors `gpui_component::form`), with field
  registration tied to state paths. (Deferred — partially obviated by
  the `state_path` two-way binding pattern that v0.2 components
  share, but a dedicated `Form` wrapper that wires up validation and
  submit semantics is still worth building.)

Each remaining component is one file in `components/`. The pattern is
established by v0.2 (typed `Props`, `state_path`/`on_change`
two-way contract, stateful cache via `RenderCx::get_or_insert_state`
when needed); this is straightforward grind work.

## 8. Public API shape (v0.1)

The bar for ergonomics, with all the moving parts visible:

```
use gpui::{Application, AppContext as _, KeyBinding, WindowOptions, actions};
use gpui_component::Root;
use json_gpui::{Spec, SpecView};
use json_gpui_component::standard_registry;

actions!(hello, [Quit]);

fn main() {
    Application::new().run(|cx| {
        gpui_component::init(cx);
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.on_action(|_: &Quit, cx| cx.quit());

        let registry = standard_registry();
        let spec: Spec = serde_json::from_str(SPEC_JSON).unwrap();

        cx.spawn(async move |cx| {
            cx.open_window(WindowOptions::default(), |window, cx| {
                let view = cx.new(|cx| {
                    SpecView::new(spec, registry, window, cx)
                        .on_action(|name, params, _window, _cx| {
                            println!("[hello] action `{name}` with params {params}");
                        })
                });
                cx.new(|cx| Root::new(view, window, cx))
            }).expect("failed to open window");
        }).detach();

        cx.activate(true);
    });
}
```

That's the bar. Three lines of meaningful API:
`standard_registry()`, `SpecView::new`, `on_action`.

Registering custom components stays equally tight:

```
use json_gpui::{registry, RenderCx};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Deserialize, JsonSchema)]
struct StatProps { label: String, value: String }

let custom = json_gpui_component::standard_builder()
    .register::<StatProps, _>(
        "Stat",
        "A label-and-value pair displayed prominently.",
        |props, _cx, _w, _app| {
            gpui::div()
                .child(props.label.clone())
                .child(props.value.clone())
                .into_any_element()
        },
    )
    .build();
```

## 9. Milestones

| Version  | Scope                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     | Effort    |
| -------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------- |
| **0.1**  | ✅ Workspace, core, render, component pack (9 stateless widgets), hello example. State + expressions + actions wired. Action dispatch via `WeakEntity<SpecView>`. 53 passing core tests.                                                                                                                                                                                                                                                                                                  | ~1 week   |
| **0.2**  | ✅ Stateful component cache. Visibility short-circuiting. Watcher dispatch. Added `Input`, `Checkbox`, `Switch`, `Slider`, `Markdown`, `Progress`, `Tabs`. `Select`, `Table`, `Dialog` deferred to v0.3. Hello example expanded into a working state-bound form demo. 71 passing unit tests across the workspace.                                                                                                                                                                         | ~1 week   |
| **0.3**  | ✅ Live LLM demo (`examples/chat`) — full-spec round-trip only, no streaming. Anthropic blocking client, three-tier (direct → fence-strip → brace-walk) spec extractor, `ChatView` reusing one `SpecView` across turns, `Catalog::prompt`-driven system prompt. Plus the registry-boundary null-prop scrub (§6.10) discovered while iterating against Sonnet. 97 passing unit tests across the workspace (up from 71). `$computed` function library still pending as an orthogonal track. | ~1.5 days |
| **0.4**  | `json-gpui-stream` crate (tolerant parser via `partial_json_fixer`) + streaming Anthropic SSE client. `examples/chat` upgraded to render partial specs as they arrive. Patch synthesis from snapshot diffs deferred until profiling justifies it.                                                                                                                                                                                                                                         | ~3–5 days |
| **0.5**  | `json-gpui-mcp` adapter. `json-gpui-devtools` panel. Multi-window/Dock support. Spec validation against catalog at parse time. **Stable public API.**                                                                                                                                                                                                                                                                                                                                     | ~1 week   |
| **0.6+** | Full component coverage (~50 widgets). Upstream wire-compat (`core::json_patch`, NDJSON decoder, `MixedStreamParser`). Codegen tools. Performance tuning (avoid full re-renders on partial state changes). Snapshot testing harness.                                                                                                                                                                                                                                                      | ongoing   |

## 10. Open questions

These are unresolved and worth thinking about before they harden by accident:

1. **Per-element error isolation.** When a renderer's `Props` deserialization
   fails, we render a visible error element in place. Should the rest of the
   subtree still render, or should the entire subtree be replaced? Current
   behavior: rest renders. Pros: forgiving to LLM mistakes. Cons: can
   produce structurally weird trees.

2. **Action params validation.** `ActionDef::params_schema` exists in the
   catalog but is not enforced at dispatch time. Should the renderer
   schema-validate action params against the catalog before forwarding?
   Performance cost vs. correctness cost.

3. **State scoping.** Currently one global `StateModel` per `SpecView`.
   Some upstream uses ("repeat scope") want per-subtree state. Worth
   adding before v1.0 lands; designing it later means breaking changes.

4. **Watch firing semantics.** Should watchers fire synchronously during
   the `setState` dispatch, or asynchronously after the render settles?
   Synchronous is simpler; asynchronous matches upstream more precisely.

5. **Spec validation strictness.** Today missing element ids and unknown
   component types render visible fallbacks. In production, hosts may
   prefer to reject the whole spec at parse time. A `Spec::validate(catalog)`
   API would be nice.

6. **Streaming + state interaction.** What happens to in-flight state when
   a streamed spec replaces an element whose ancestor was the source of a
   `setState` action? Need a clear semantics; current best guess is "state
   is decoupled from spec; ids that disappear lose state on debounce".

7. **Should `register_raw` also null-scrub?** Today the registry-boundary
   null-prop scrub (§6.10) only runs inside `RegistryBuilder::register`,
   not `register_raw`. The reasoning is that `register_raw` exists
   precisely for components whose prop shape is genuinely dynamic, and
   silently dropping `null` keys could mask real bugs in adapter code
   wrapping legacy JSON contracts. But it does mean a host that exposes
   only `register_raw` components has to re-implement the scrub itself
   to get the same LLM-friendly behavior. Options: (a) keep the
   asymmetry and document it, (b) scrub by default with an opt-out
   parameter, (c) extract `scrub_nulls` into a public helper so
   `register_raw` users can call it explicitly. Lean (c) for now, but
   worth revisiting once a non-trivial `register_raw` use case shows up.

These are good "Design notes" entries for individual PRs as they're
resolved.

## 11. Out of scope (forever, probably)

- **Server-side rendering / hydration.** GPUI is native; there's no
  hydration story.
- **CSS-in-JSON.** Don't try to expose every Tailwind class through props.
  Components own their styling; props are _semantic_, not visual.
- **Inline component definitions.** No `{ "type": "Inline", "render": "..." }`
  escape hatch. The whole point is the catalog constraint.
- **General-purpose JavaScript expressions.** The expression language is
  deliberately tiny. `$computed` is the escape hatch when you need
  arbitrary computation.
- **Two-way binding without explicit actions.** `$bindState` (a TODO from
  upstream) might land, but only if it can be expressed without
  introducing implicit mutation paths.

## 12. References

- Upstream framework: <https://github.com/vercel-labs/json-render>
- GPUI: <https://gpui.rs>
- gpui-component: <https://github.com/longbridge/gpui-component>
- Zed (where GPUI lives): <https://github.com/zed-industries/zed>
- The `chatai` host application this was prototyped against: sibling
  repo to this one in the same workspace.
