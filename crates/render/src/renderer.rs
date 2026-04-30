//! [`SpecView`] — the GPUI view that turns a [`Spec`] into native elements.
//!
//! `SpecView` walks the spec recursively, dispatching each element to its
//! registered renderer in the [`Registry`]. State lives in an
//! `Entity<StateModel>` observed by the view so that mutations from `setState`
//! actions trigger a re-render, and dynamic-prop expressions are resolved
//! against the current state snapshot before the renderer ever sees them.
//!
//! ## Action dispatch
//!
//! Components in a registered renderer can dispatch named actions via the
//! [`ActionDispatcher`](crate::ActionDispatcher) handed to them through
//! [`RenderCx`]. The dispatcher captures a `WeakEntity<SpecView>` and routes
//! every emit back through [`SpecView::dispatch_action`], where:
//!
//! - The built-in `setState` action mutates the state model directly.
//! - Any other action is forwarded to a host-supplied
//!   [`ActionHandler`] registered via [`SpecView::on_action`].
//!
//! Dispatch always happens with both `&mut Window` and `&mut Context<Self>`
//! in scope, so handlers have full GPUI access — they can spawn tasks,
//! navigate, open dialogs, etc.
//!
//! ## Stateful sub-entities (v0.2)
//!
//! Stateful component renderers (`Input`, `Select`, `Slider`, …) need their
//! own GPUI [`Entity<...State>`](gpui::Entity) that survives across renders.
//! `SpecView` owns a [`StatefulCache`] keyed by [`ElementId`]; renderers
//! reach it through [`RenderCx::get_or_insert_state`]. Entries for element
//! ids that no longer appear in the spec are evicted at the end of every
//! render pass.
//!
//! ## Visibility short-circuiting (v0.2)
//!
//! Each [`Element::visible`] expression is resolved against the current
//! state. If any expression is falsy, the element renders as an empty
//! placeholder and its children are not visited. State for the hidden
//! subtree's element ids stays in the cache (visibility toggles cheap).
//!
//! ## Watcher dispatch (v0.2)
//!
//! Each [`Element::watch`] entry maps a JSON-Pointer state path to an
//! action that should fire when the value at that path changes. `SpecView`
//! tracks `(element_id, watched_path) -> last_value` snapshots and, after
//! every render, compares them against the current state. Watchers do not
//! fire on initial observation; only on subsequent changes. Action
//! dispatch is deferred to the end of the current effect cycle via
//! [`Window::defer`] so watchers can themselves emit `setState` without
//! causing re-entrant renders.
//!
//! ## v0.1 carryovers
//!
//! - **Streaming patches** — applying a [`PatchBatch`] in place is
//!   supported via [`SpecView::apply_patches`] but the streaming compiler
//!   that emits them lives in `json-gpui-stream`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, IntoElement, ParentElement, Render, SharedString,
    Styled, Window, div,
};

use json_gpui_core::action::{
    ActionParams, CLEAR_NOTIFICATIONS_ACTION, NOTIFY_ACTION, NotifyLevel, NotifyParams,
    SET_STATE_ACTION, SetStateParams,
};
use json_gpui_core::expr::{ComputedFns, EvalReport, Evaluator};
use json_gpui_core::patch::PatchBatch;
use json_gpui_core::spec::{Element, ElementId, Spec};
use json_gpui_core::state::StateModel;

use crate::cache::StatefulCache;
use crate::context::{ActionDispatcher, RenderCx, StateCache};
use crate::registry::Registry;

/// Diagnostic callback. Invoked with each [`EvalReport`] produced while
/// resolving an element's props or visibility expressions.
///
/// The default is `None`. Use [`SpecView::on_eval_report`] to wire up
/// devtools, logging, or test assertions.
pub type EvalReportSink = Arc<dyn Fn(&ElementId, &EvalReport) + Send + Sync + 'static>;

/// Host-supplied handler for actions emitted from the spec.
///
/// Receives the action name, its resolved JSON params, plus the active
/// [`Window`] and [`Context<SpecView>`] so handlers can update entities,
/// dispatch typed GPUI actions, spawn tasks, navigate, etc.
///
/// The built-in `setState` action is intercepted by [`SpecView`] before
/// reaching this handler.
pub type ActionHandler =
    Arc<dyn Fn(&str, &ActionParams, &mut Window, &mut Context<SpecView>) + Send + Sync + 'static>;

/// Key used to track per-element-per-path watcher snapshots.
type WatchKey = (ElementId, String);

/// A GPUI view that renders a [`Spec`] using a [`Registry`].
///
/// Constructed via [`SpecView::new`] inside `cx.new(|cx| ...)`. Holds:
///
/// - The current `Spec` (replaceable via [`SpecView::set_spec`]).
/// - A shared [`Registry`] of components.
/// - An `Entity<StateModel>` for `$state` lookups and `setState` mutations.
/// - An optional [`ActionHandler`] for non-builtin actions.
/// - A [`ComputedFns`] registry for `$computed` expressions.
/// - A per-element-id stateful cache for `Input`/`Select`/`Slider`/…
///   sub-entities.
/// - A `last_observed` map tracking watched-state-path snapshots, used to
///   fire `Element::watch` handlers when their values change.
pub struct SpecView {
    spec: Spec,
    registry: Arc<Registry>,
    state: Entity<StateModel>,
    computed: ComputedFns,
    action_handler: Option<ActionHandler>,
    eval_report_sink: Option<EvalReportSink>,
    cache: StatefulCache,
    last_observed: HashMap<WatchKey, serde_json::Value>,
}

impl std::fmt::Debug for SpecView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpecView")
            .field("spec_root", &self.spec.root)
            .field("element_count", &self.spec.elements.len())
            .field("registry_len", &self.registry.len())
            .field("cache_len", &self.cache.len())
            .field("watcher_snapshots", &self.last_observed.len())
            .field("has_action_handler", &self.action_handler.is_some())
            .field("has_eval_report_sink", &self.eval_report_sink.is_some())
            .finish_non_exhaustive()
    }
}

impl SpecView {
    /// Construct a new `SpecView` with an empty state model.
    pub fn new(
        spec: Spec,
        registry: Arc<Registry>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let state = cx.new(|_| StateModel::empty());
        Self::with_state(spec, registry, state, cx)
    }

    /// Construct a `SpecView` reusing an existing state entity.
    ///
    /// Useful when several `SpecView`s share state, or when state is
    /// pre-populated by the host application before the view exists.
    pub fn with_state(
        spec: Spec,
        registry: Arc<Registry>,
        state: Entity<StateModel>,
        cx: &mut Context<Self>,
    ) -> Self {
        // Re-render whenever the state model changes.
        cx.observe(&state, |_, _, cx| cx.notify()).detach();

        Self {
            spec,
            registry,
            state,
            computed: ComputedFns::new(),
            action_handler: None,
            eval_report_sink: None,
            cache: StatefulCache::new(),
            last_observed: HashMap::new(),
        }
    }

    /// Borrow the current spec.
    pub fn spec(&self) -> &Spec {
        &self.spec
    }

    /// Replace the entire spec and re-render.
    ///
    /// Stateful sub-entities for ids that survive the swap are preserved;
    /// entries for ids that disappear are evicted on the next render pass.
    pub fn set_spec(&mut self, spec: Spec, cx: &mut Context<Self>) {
        self.spec = spec;
        cx.notify();
    }

    /// Apply a [`PatchBatch`] to the current spec and re-render if anything
    /// changed. Returns the number of ops that actually mutated the spec.
    pub fn apply_patches(&mut self, batch: &PatchBatch, cx: &mut Context<Self>) -> usize {
        let applied = batch.apply(&mut self.spec);
        if applied > 0 {
            cx.notify();
        }
        applied
    }

    /// Borrow the state entity. Useful for the host to pre-seed or observe
    /// state outside the view.
    pub fn state(&self) -> &Entity<StateModel> {
        &self.state
    }

    /// Borrow the registry.
    pub fn registry(&self) -> &Arc<Registry> {
        &self.registry
    }

    /// Register a `$computed` function. Chainable.
    pub fn with_computed<F>(mut self, name: impl Into<String>, f: F) -> Self
    where
        F: Fn(&serde_json::Value) -> Result<serde_json::Value, json_gpui_core::expr::EvalError>
            + Send
            + Sync
            + 'static,
    {
        self.computed = self.computed.with(name, f);
        self
    }

    /// Set the host action handler. Chainable.
    ///
    /// The handler is invoked for any action name other than the built-in
    /// `setState`, which is processed by the view directly.
    ///
    /// # Re-entrancy
    ///
    /// The handler runs from inside [`SpecView::dispatch_action`], which
    /// means the `SpecView` entity is already being updated when the
    /// handler fires. **Do not** call `cx.entity().read(cx)` (or
    /// otherwise read/update the `SpecView` entity) from within the
    /// handler — GPUI will panic with `cannot read SpecView while it is
    /// already being updated`.
    ///
    /// Instead, capture any sub-entities you need (typically the
    /// [`StateModel`] returned by [`SpecView::state`]) *before*
    /// registering the handler and `move` them into the closure:
    ///
    /// ```ignore
    /// let state_entity = view.state().clone();
    /// view.on_action(move |name, params, _window, cx| match name {
    ///     "reset" => {
    ///         state_entity.update(cx, |state, cx| {
    ///             // mutate state…
    ///             cx.notify();
    ///         });
    ///     }
    ///     _ => {}
    /// });
    /// ```
    ///
    /// A future revision of this API may change the handler signature to
    /// pass the `StateModel` (and other commonly-needed handles) directly,
    /// removing the need for hosts to capture them manually. Until then,
    /// the capture-before-register pattern above is the recommended
    /// approach.
    pub fn on_action<F>(mut self, handler: F) -> Self
    where
        F: Fn(&str, &ActionParams, &mut Window, &mut Context<SpecView>) + Send + Sync + 'static,
    {
        self.action_handler = Some(Arc::new(handler));
        self
    }

    /// Set a sink to receive expression evaluation diagnostics. Chainable.
    pub fn on_eval_report<F>(mut self, sink: F) -> Self
    where
        F: Fn(&ElementId, &EvalReport) + Send + Sync + 'static,
    {
        self.eval_report_sink = Some(Arc::new(sink));
        self
    }

    /// Number of cached stateful sub-entities. Mostly useful for tests
    /// and devtools that want to verify cache behavior.
    pub fn cache_len(&self) -> usize {
        self.cache.len()
    }

    /// Drop every cached stateful sub-entity. Use this when the host
    /// wants to discard `Input`/`Select`/… state along with a wholesale
    /// spec replacement; ordinarily the renderer's per-render eviction
    /// handles cleanup automatically.
    pub fn clear_cache(&mut self, cx: &mut Context<Self>) {
        self.cache.clear();
        self.last_observed.clear();
        cx.notify();
    }

    /// Dispatch an action emitted by a rendered component.
    ///
    /// Three names are intercepted as built-ins before reaching the host's
    /// [`ActionHandler`]:
    ///
    /// - `setState` — mutates the [`StateModel`] directly.
    /// - `notify` — pushes a toast onto the window's notification list.
    /// - `clearNotifications` — clears every active toast.
    ///
    /// Built-ins exist so the most common chat-driven side effects work
    /// with zero host wiring; specs that only need them can run against a
    /// `SpecView` with no `on_action` handler at all. Any other action
    /// name is forwarded to the host handler if one is registered.
    pub fn dispatch_action(
        &mut self,
        name: &str,
        params: &ActionParams,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match name {
            SET_STATE_ACTION => {
                self.apply_set_state(params, cx);
                return;
            }
            NOTIFY_ACTION => {
                self.apply_notify(params, window, cx);
                return;
            }
            CLEAR_NOTIFICATIONS_ACTION => {
                self.apply_clear_notifications(window, cx);
                return;
            }
            _ => {}
        }
        if let Some(handler) = self.action_handler.clone() {
            handler(name, params, window, cx);
        }
    }

    fn apply_set_state(&mut self, params: &ActionParams, cx: &mut Context<Self>) {
        let parsed: SetStateParams = match serde_json::from_value(params.clone()) {
            Ok(p) => p,
            Err(_) => return,
        };
        self.state.update(cx, |state, cx| {
            let _ = state.set(&parsed.state_path, parsed.value);
            cx.notify();
        });
    }

    /// Push a toast notification through the host window.
    ///
    /// Mis-shaped params (e.g. missing `message`) are silently dropped
    /// rather than surfaced as an error toast — specs are LLM-emitted and
    /// occasionally drift, and a runtime crash on every malformed action
    /// would be worse than a missing notification.
    fn apply_notify(&mut self, params: &ActionParams, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_component::WindowExt as _;
        use gpui_component::notification::Notification;

        let parsed: NotifyParams = match serde_json::from_value(params.clone()) {
            Ok(p) => p,
            Err(_) => return,
        };
        if parsed.message.is_empty() {
            return;
        }

        // Marker type used to scope `Notification::id1` keys so a `notify`
        // action with the same `id` replaces the previous toast instead of
        // stacking. Local to this method because no caller outside of the
        // renderer ever needs to reference it.
        struct JsonGpuiNotify;

        let mut note = Notification::new().message(parsed.message);
        note = match parsed.level {
            NotifyLevel::Info => {
                note.with_type(gpui_component::notification::NotificationType::Info)
            }
            NotifyLevel::Success => {
                note.with_type(gpui_component::notification::NotificationType::Success)
            }
            NotifyLevel::Warning => {
                note.with_type(gpui_component::notification::NotificationType::Warning)
            }
            NotifyLevel::Error => {
                note.with_type(gpui_component::notification::NotificationType::Error)
            }
        };
        if let Some(title) = parsed.title {
            note = note.title(title);
        }
        if let Some(autohide) = parsed.autohide {
            note = note.autohide(autohide);
        }
        if let Some(id) = parsed.id {
            note = note.id1::<JsonGpuiNotify>(SharedString::from(id));
        }

        window.push_notification(note, cx);
    }

    /// Dismiss every active toast notification on the host window.
    fn apply_clear_notifications(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_component::WindowExt as _;
        window.clear_notifications(cx);
    }

    /// Render the entire spec, starting from the root.
    fn render_root(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let root_id = self.spec.root.clone();
        self.render_node(&root_id, window, cx)
            .unwrap_or_else(|| missing_element(&root_id).into_any_element())
    }

    /// Render a single element by id, recursing into its children.
    ///
    /// Returns `None` if the id is not present in the spec; callers
    /// substitute a [`missing_element`] fallback. This keeps the recursive
    /// path `Option`-typed so partial specs (mid-stream) don't blow up.
    fn render_node(
        &mut self,
        id: &ElementId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let element = self.spec.get(id)?.clone();
        Some(self.render_element(id, &element, window, cx))
    }

    fn render_element(
        &mut self,
        id: &ElementId,
        element: &Element,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Visibility short-circuit: if any visibility expression is falsy,
        // skip the entire subtree. We render an empty `div` so layout
        // siblings don't have to special-case None.
        if !element.visible.is_empty() {
            let state_ref = self.state.read(cx);
            let evaluator = Evaluator::new(state_ref, &self.computed);
            let visible = element
                .visible
                .iter()
                .all(|expr| evaluator.resolve_bool(expr));
            if !visible {
                return div().into_any_element();
            }
        }

        // Look up and clone the renderer Arc so the immutable borrow of the
        // registry ends before we hand out a mutable borrow of `self.cache`.
        let renderer = match self.registry.renderer(&element.type_name) {
            Some(r) => r.clone(),
            None => return unknown_component(&element.type_name).into_any_element(),
        };

        // Resolve dynamic prop expressions against the current state.
        let resolved_props = {
            let state_ref = self.state.read(cx);
            let evaluator = Evaluator::new(state_ref, &self.computed);
            let (resolved, report) = evaluator.resolve_with_report(&element.props);
            if !report.is_empty() {
                if let Some(sink) = self.eval_report_sink.as_ref() {
                    sink(id, &report);
                }
            }
            resolved
        };

        // Render children first so component renderers receive ready
        // elements. Recursion is safe because each call returns before the
        // next sibling, so the `&mut self` borrow is sequential.
        let children: Vec<AnyElement> = element
            .children
            .iter()
            .map(|child_id| {
                self.render_node(child_id, window, cx)
                    .unwrap_or_else(|| missing_element(child_id).into_any_element())
            })
            .collect();

        let dispatcher = ActionDispatcher::new(cx.weak_entity());

        // Take a state snapshot for the duration of this renderer call. We
        // clone here so the renderer can borrow the snapshot freely without
        // tangling lifetimes with `cx`. Renderers that need fresh state
        // should re-resolve on user interaction by emitting an action and
        // reading state again on the next render pass.
        let state_snapshot = self.state.read(cx).clone();

        let render_cx = RenderCx {
            id,
            element,
            props: &resolved_props,
            children,
            dispatcher,
            state: &state_snapshot,
            cache: StateCache {
                id,
                inner: &mut self.cache,
            },
        };

        renderer(render_cx, window, cx)
    }

    /// After a render walk, fire any watchers whose observed state path
    /// has changed since the previous render.
    ///
    /// On the first observation of an `(element_id, path)` pair we record
    /// the current value but do not fire — watchers fire only on a real
    /// change. Updates to `last_observed` happen *before* dispatch so a
    /// watcher that emits `setState` on its own watched path doesn't loop.
    ///
    /// Dispatches are deferred via [`Window::defer`] so the watcher's
    /// action runs after the current effect cycle settles, avoiding
    /// re-entrant renders.
    fn process_watchers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Snapshot watcher metadata so we can release the borrow of
        // `self.spec` before mutating `self.last_observed` below.
        let watchers: Vec<(ElementId, String, String, serde_json::Value)> = self
            .spec
            .elements
            .iter()
            .flat_map(|(id, element)| {
                element.watch.iter().map(move |(path, handler)| {
                    (
                        id.clone(),
                        path.clone(),
                        handler.action.clone(),
                        handler.params.clone(),
                    )
                })
            })
            .collect();

        if watchers.is_empty() {
            // Even with no watchers we still want to GC stale snapshots
            // that may linger after a spec swap.
            self.evict_stale_watch_snapshots();
            return;
        }

        let mut to_dispatch: Vec<(String, serde_json::Value)> = Vec::new();
        {
            let state_ref = self.state.read(cx);
            for (id, path, action, params_template) in watchers {
                let current = state_ref
                    .get(&path)
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                let key: WatchKey = (id, path);
                match self.last_observed.get(&key) {
                    None => {
                        // First observation: record without firing.
                        self.last_observed.insert(key, current);
                    }
                    Some(prev) if prev == &current => {
                        // No change — nothing to do.
                    }
                    Some(_) => {
                        // Update the snapshot first so a watcher that
                        // mutates its own watched path doesn't loop.
                        self.last_observed.insert(key, current);
                        to_dispatch.push((action, params_template));
                    }
                }
            }
        }

        self.evict_stale_watch_snapshots();

        if to_dispatch.is_empty() {
            return;
        }

        let weak = cx.weak_entity();
        for (action, params_template) in to_dispatch {
            let weak = weak.clone();
            window.defer(cx, move |window, app| {
                let _ = weak.update(app, |this, cx| {
                    let resolved_params = {
                        let state_ref = this.state.read(cx);
                        let evaluator = Evaluator::new(state_ref, &this.computed);
                        evaluator.resolve(&params_template)
                    };
                    this.dispatch_action(&action, &resolved_params, window, cx);
                });
            });
        }
    }

    /// Drop any `last_observed` snapshots whose element id is no longer
    /// in the spec. Keeps the map from growing without bound across
    /// streaming patch sequences.
    fn evict_stale_watch_snapshots(&mut self) {
        let live: HashSet<&ElementId> = self.spec.elements.keys().collect();
        self.last_observed
            .retain(|(id, _path), _| live.contains(id));
    }

    /// Drop cached stateful sub-entities whose element ids no longer
    /// exist in the spec. Called automatically at the end of each render.
    fn evict_stale_cache(&mut self) {
        let live: HashSet<ElementId> = self.spec.elements.keys().cloned().collect();
        self.cache.retain(&live);
    }
}

impl Render for SpecView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_component::Root;

        let body = self.render_root(window, cx);
        self.evict_stale_cache();
        self.process_watchers(window, cx);

        // `Root::render` itself does not draw the sheet, dialog, or
        // notification overlays — the first-level view is expected to
        // pull each layer in as a child. We do that here so the
        // built-in `notify` / `clearNotifications` actions actually
        // produce visible toasts, and so future built-in dialog /
        // sheet actions land on a surface that's already wired up.
        let sheet_layer = Root::render_sheet_layer(window, cx);
        let dialog_layer = Root::render_dialog_layer(window, cx);
        let notification_layer = Root::render_notification_layer(window, cx);

        div()
            .size_full()
            .child(body)
            .children(sheet_layer)
            .children(dialog_layer)
            .children(notification_layer)
    }
}

/// Fallback element used when an `id` referenced by `children` or `root` is
/// missing from `Spec::elements`. Streaming specs commonly hit this for a
/// frame or two before the missing element arrives.
fn missing_element(id: &str) -> impl IntoElement {
    let label: SharedString = format!("[json-gpui: missing element `{id}`]").into();
    div().child(label)
}

/// Fallback element used when an element's `type` is not present in the
/// active [`Registry`].
fn unknown_component(type_name: &str) -> impl IntoElement {
    let label: SharedString = format!("[json-gpui: unknown component `{type_name}`]").into();
    div().child(label)
}
