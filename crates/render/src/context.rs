//! Per-render-call context handed to component renderers.
//!
//! When a [`SpecView`](crate::SpecView) walks its spec to produce GPUI
//! elements, it threads a [`RenderCx`] through every component renderer.
//! This context bundles the things a renderer typically needs:
//!
//! - The element's stable id (used for keying stateful sub-entities, ARIA
//!   labels, and dev-tooling).
//! - The element being rendered (for renderers that want to introspect the
//!   raw spec).
//! - The element's *resolved* props (already passed through the
//!   `$state` / `$cond` / `$template` / `$computed` evaluator).
//! - Already-rendered children, so layout components can splat them via
//!   `.children(cx.children)`.
//! - An [`ActionDispatcher`] for emitting named actions back to the host
//!   application from event handlers. Unlike the renderer-agnostic
//!   `EmitterHandle` in `json-gpui-core`, this dispatcher carries a
//!   `WeakEntity<SpecView>` and dispatches inside a real `Window` + `App`
//!   context — which is what GPUI event handlers actually receive.
//! - A snapshot of the [`StateModel`] for the rare case a renderer wants
//!   to read state directly. Most renderers should rely on the
//!   evaluator-resolved props instead.
//! - A handle to a [`StateCache`] that lets stateful renderers
//!   (`Input`, `Select`, `Slider`, …) stash a per-element-id GPUI
//!   `Entity<...State>` that survives across re-renders. See
//!   [`RenderCx::get_or_insert_state`].
//!
//! Renderers should treat `RenderCx` as a short-lived borrow: it lives
//! only for the duration of one component's `render` call. Anything that
//! needs to outlive that call (event handlers, async tasks) should clone
//! the pieces it needs — [`ActionDispatcher`] is `Clone` and cheap to
//! capture.

use gpui::{AnyElement, App, WeakEntity, Window};
use json_gpui_core::{
    action::ActionParams,
    spec::{Element, ElementId},
    state::StateModel,
};

use crate::cache::StatefulCache;
use crate::renderer::SpecView;

/// A cheaply cloneable handle that dispatches named actions back to a
/// [`SpecView`] from inside a GPUI event handler.
///
/// `ActionDispatcher` differs from
/// [`json_gpui_core::action::EmitterHandle`] in one important way: GPUI
/// event handlers receive `&mut Window` and `&mut App`, and the only safe
/// way to mutate the owning view is via [`WeakEntity::update`] inside that
/// context. So this dispatcher requires a `Window` and `App` at call time,
/// rather than capturing them at construction.
///
/// Capture this in your `on_click` / `on_change` / etc. closures:
///
/// ```ignore
/// let dispatcher = cx.dispatcher.clone();
/// Button::new(cx.id.clone()).on_click(move |_, window, app| {
///     dispatcher.emit("submit", window, app);
/// })
/// ```
#[derive(Clone)]
pub struct ActionDispatcher {
    view: WeakEntity<SpecView>,
}

impl ActionDispatcher {
    /// Construct a dispatcher from a weak handle to the owning view.
    ///
    /// Normally constructed by [`SpecView`] itself; exposed publicly so
    /// renderer-style adapters and tests can mint dispatchers.
    pub fn new(view: WeakEntity<SpecView>) -> Self {
        Self { view }
    }

    /// Borrow the underlying weak entity handle.
    ///
    /// Mostly useful for testing and for renderer-style adapters that need
    /// to compose their own update closures around the same view.
    pub fn view(&self) -> &WeakEntity<SpecView> {
        &self.view
    }

    /// Dispatch a parameter-less action.
    pub fn emit(&self, name: &str, window: &mut Window, app: &mut App) {
        self.emit_with(name, &serde_json::Value::Null, window, app);
    }

    /// Dispatch an action with the given JSON parameters.
    ///
    /// If the underlying view has been dropped, the dispatch is silently
    /// discarded — the same way GPUI's own `WeakEntity::update` returns an
    /// error that we can safely ignore here.
    pub fn emit_with(&self, name: &str, params: &ActionParams, window: &mut Window, app: &mut App) {
        let name = name.to_string();
        let params = params.clone();
        let _ = self.view.update(app, |view, cx| {
            view.dispatch_action(&name, &params, window, cx);
        });
    }
}

impl std::fmt::Debug for ActionDispatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActionDispatcher").finish_non_exhaustive()
    }
}

/// Mutable handle to the [`SpecView`]'s per-element-id stateful cache,
/// scoped to a single element's render call.
///
/// Stateful component renderers (e.g. `Input`, `Select`, `Slider`) use this
/// to construct a GPUI `Entity<...State>` once and reuse it across
/// re-renders, mirroring React's `useState`. The cache is keyed by the
/// element's stable id (see [`ElementId`]) so the same element across two
/// successive specs gets the same backing entity.
///
/// Renderers usually go through [`RenderCx::get_or_insert_state`] rather
/// than touching this type directly — that helper takes care of the
/// `Box<dyn Any>` plumbing and returns an owned, cheaply cloneable handle
/// to the cached value (typically a `gpui::Entity<T>`).
pub struct StateCache<'a> {
    pub(crate) id: &'a ElementId,
    pub(crate) inner: &'a mut StatefulCache,
}

impl std::fmt::Debug for StateCache<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StateCache")
            .field("id", self.id)
            .finish_non_exhaustive()
    }
}

impl<'a> StateCache<'a> {
    /// Borrow a typed cached value for this element's id, building it via
    /// `init` on first access (or on type mismatch from a previous render).
    ///
    /// `T` is typically a GPUI [`Entity<U>`](gpui::Entity), since those are
    /// cheap to clone and are the natural unit of state in GPUI.
    pub fn get_or_insert_with<T, F>(&mut self, init: F) -> &mut T
    where
        T: 'static,
        F: FnOnce() -> T,
    {
        self.inner.get_or_insert_with::<T, F>(self.id, init)
    }

    /// Borrow an existing cached value of type `T` for this element's id.
    ///
    /// Returns `None` if there is no entry, or the entry is of a different
    /// type. Most renderers should prefer [`Self::get_or_insert_with`].
    pub fn get<T: 'static>(&self) -> Option<&T> {
        self.inner.get::<T>(self.id)
    }
}

/// Context passed to every component renderer for a single render call.
///
/// `RenderCx` is constructed by [`SpecView`] immediately before invoking
/// the renderer for an element, and dropped immediately after. Renderers
/// borrow from it freely; `cache` is the only mutable handle.
///
/// The lifetime parameter `'a` ties the borrow to the surrounding render
/// walk, preventing accidental retention past a single frame.
pub struct RenderCx<'a> {
    /// Stable id of the element being rendered.
    ///
    /// Renderers should use this as the basis for any `gpui::ElementId`s
    /// they construct, both so stateful widgets reuse their per-id
    /// `Entity`s across renders and so devtools can correlate elements
    /// with the spec.
    pub id: &'a ElementId,

    /// The full element being rendered.
    ///
    /// Most renderers only need [`Self::props`] and [`Self::children`],
    /// but a few (devtools, debug overlays, components that introspect the
    /// spec) want the raw element. Note that `element.props` is the
    /// *unresolved* value; prefer the resolved [`Self::props`] field
    /// below.
    pub element: &'a Element,

    /// Element props after dynamic-prop expressions (`$state`, `$cond`,
    /// `$template`, `$computed`) have been resolved against the current
    /// [`StateModel`].
    ///
    /// Renderers typically deserialize this into their own typed `Props`
    /// struct via `serde_json::from_value`. The renderer crate's
    /// [`RegistryBuilder::register`](crate::RegistryBuilder::register)
    /// helper does this deserialization automatically; renderers
    /// registered via
    /// [`RegistryBuilder::register_raw`](crate::RegistryBuilder::register_raw)
    /// must do it themselves.
    pub props: &'a serde_json::Value,

    /// Already-rendered children, in the order they appear in
    /// [`Element::children`].
    ///
    /// Layout containers attach these via `.children(cx.children)`.
    /// Components that don't accept children (e.g. `Button`) drop them.
    /// Single-child components consume `cx.children.into_iter().next()`.
    pub children: Vec<AnyElement>,

    /// Dispatcher for emitting named actions back to the host application.
    ///
    /// Cloned cheaply (it wraps a `WeakEntity`). Capture this dispatcher
    /// in event-handler closures that need to outlive this render call:
    ///
    /// ```ignore
    /// let dispatcher = cx.dispatcher.clone();
    /// Button::new(cx.id.clone()).on_click(move |_, window, app| {
    ///     dispatcher.emit("submit", window, app);
    /// })
    /// ```
    pub dispatcher: ActionDispatcher,

    /// Read-only snapshot of the current [`StateModel`].
    ///
    /// Renderers rarely need this directly — dynamic prop values are
    /// already resolved into [`Self::props`] before the renderer is
    /// invoked. It's exposed for components that want to peek at sibling
    /// state (for example, a form section that wants to read the entire
    /// form scope).
    pub state: &'a StateModel,

    /// Mutable handle to the per-element-id stateful cache.
    ///
    /// Stateful renderers (`Input`, `Select`, `Slider`, …) call
    /// [`RenderCx::get_or_insert_state`] on this to fetch-or-construct a
    /// GPUI `Entity<...State>` keyed by the element id. The cache survives
    /// across re-renders for the lifetime of the [`SpecView`].
    pub cache: StateCache<'a>,
}

impl<'a> RenderCx<'a> {
    /// Construct a new `RenderCx`.
    ///
    /// Normally called by [`SpecView`] and not by component renderers
    /// themselves. It's public so out-of-tree renderer implementations
    /// and tests can mint a context.
    pub fn new(
        id: &'a ElementId,
        element: &'a Element,
        props: &'a serde_json::Value,
        children: Vec<AnyElement>,
        dispatcher: ActionDispatcher,
        state: &'a StateModel,
        cache: StateCache<'a>,
    ) -> Self {
        Self {
            id,
            element,
            props,
            children,
            dispatcher,
            state,
            cache,
        }
    }

    /// Take ownership of `children`, leaving an empty `Vec` behind.
    ///
    /// Useful for layout components that consume their children once and
    /// don't want to clone them out of the borrow.
    pub fn take_children(&mut self) -> Vec<AnyElement> {
        std::mem::take(&mut self.children)
    }

    /// Return the first child if present, dropping any others.
    ///
    /// Convenience for single-child components like wrappers or cards
    /// that expect at most one child element.
    pub fn first_child(&mut self) -> Option<AnyElement> {
        self.children.drain(..).next()
    }

    /// Convenience: dispatch a parameter-less action through this
    /// context's dispatcher.
    pub fn emit(&self, action: &str, window: &mut Window, app: &mut App) {
        self.dispatcher.emit(action, window, app);
    }

    /// Convenience: dispatch an action with the given parameters through
    /// this context's dispatcher.
    pub fn emit_with(
        &self,
        action: &str,
        params: &ActionParams,
        window: &mut Window,
        app: &mut App,
    ) {
        self.dispatcher.emit_with(action, params, window, app);
    }

    /// Fetch-or-create a stateful sub-entity keyed by this element's id.
    ///
    /// Use this from stateful component renderers to lazily construct a
    /// GPUI `Entity<SomeState>` (e.g. `Entity<InputState>`) on the first
    /// render and re-use it on every subsequent render. Returns a mutable
    /// borrow of the cached value; renderers that want to outlive the
    /// borrow (for example, to clone the [`Entity`](gpui::Entity) into an
    /// element constructor) should clone or copy out before any further
    /// `RenderCx` method that re-borrows the cache.
    ///
    /// ```ignore
    /// use gpui::Entity;
    /// use gpui_component::input::{Input, InputState};
    ///
    /// let state: Entity<InputState> = cx
    ///     .get_or_insert_state(window, app, |window, app| {
    ///         app.new(|cx| InputState::new(window, cx).placeholder("Type here"))
    ///     })
    ///     .clone();
    /// Input::new(&state).into_any_element()
    /// ```
    ///
    /// `T` is intentionally not constrained to `Clone`, so renderers can
    /// store auxiliary handles like
    /// [`gpui::Subscription`](gpui::Subscription) that are not cloneable
    /// alongside the entity itself.
    ///
    /// Note: `init` runs at most once per element id (until the element id
    /// is removed from the spec, at which point the cached value is
    /// dropped on the next eviction pass).
    pub fn get_or_insert_state<T, F>(
        &mut self,
        window: &mut Window,
        app: &mut App,
        init: F,
    ) -> &mut T
    where
        T: 'static,
        F: FnOnce(&mut Window, &mut App) -> T,
    {
        self.cache.get_or_insert_with::<T, _>(|| init(window, app))
    }
}

impl std::fmt::Debug for RenderCx<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RenderCx")
            .field("id", self.id)
            .field("element_type", &self.element.type_name)
            .field("children", &self.children.len())
            .finish_non_exhaustive()
    }
}
