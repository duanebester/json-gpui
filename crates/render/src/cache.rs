//! Per-element-id cache for stateful sub-entities.
//!
//! Some components in the standard pack (and any custom pack) need their own
//! GPUI [`Entity`](gpui::Entity)-backed state that must persist across
//! re-renders of a [`SpecView`](crate::SpecView). The canonical examples are
//! [`InputState`](gpui_component::input::InputState),
//! [`SelectState`](gpui_component::select::SelectState), and
//! [`SliderState`](gpui_component::slider::SliderState): each is constructed
//! via `cx.new(...)` and then borrowed by every render until the user
//! interacts with the widget enough to mutate its internal state.
//!
//! In React, this is what `useState` solves. In GPUI, it requires explicit
//! per-id storage because there is no implicit hook context. This module
//! provides that storage as a flat map keyed by [`ElementId`].
//!
//! ## Lifetime
//!
//! Entries live as long as the surrounding [`SpecView`]. The `SpecView` itself
//! holds the cache, and entries are cleared in bulk when the view is dropped
//! (see GPUI's normal entity-drop semantics). Eviction of stale ids — element
//! ids that vanish from the spec — is performed by [`StatefulCache::retain`],
//! which the renderer calls after each spec walk with the set of ids that
//! were actually visited.
//!
//! ## Type discipline
//!
//! Entries are stored as `Box<dyn Any>`. `get_or_insert_with` enforces type
//! consistency at retrieval time: if the same element id is asked for two
//! different types in successive renders (which can happen if the LLM swaps
//! a `Button` for an `Input` while reusing an id), the second call simply
//! replaces the entry and constructs a fresh state of the new type.
//!
//! `Box<dyn Any>` (rather than `Box<dyn Any + Send + Sync>`) is deliberate:
//! GPUI [`Entity`](gpui::Entity) handles aren't intended to cross thread
//! boundaries during normal use, and the cache is only ever read or mutated
//! on the foreground thread inside `SpecView::render`.
//!
//! ## Usage
//!
//! Component renderers retrieve their state through
//! [`RenderCx::get_or_insert_state`](crate::RenderCx::get_or_insert_state),
//! which wraps the cache so renderers don't have to thread it explicitly:
//!
//! ```ignore
//! use gpui::{AppContext as _, Entity};
//! use gpui_component::input::{Input, InputState};
//!
//! // `get_or_insert_state` returns `&mut T`. Clone out the cheap
//! // `Entity` handle before constructing the element so the cache
//! // borrow is released by the time we build `Input`.
//! let state: Entity<InputState> = cx
//!     .get_or_insert_state(window, app, |window, app| {
//!         app.new(|cx| InputState::new(window, cx).placeholder("Type here"))
//!     })
//!     .clone();
//! Input::new(&state).into_any_element()
//! ```

use std::any::{Any, TypeId};
use std::collections::{HashMap, HashSet};

use json_gpui_core::spec::ElementId;

/// Stash of per-element-id stateful values, used by stateful component
/// renderers to persist sub-entities (`InputState`, `SelectState`, …) across
/// re-renders of a [`SpecView`](crate::SpecView).
///
/// Entries are stored erased as `Box<dyn Any>` and recovered by their
/// [`TypeId`] on access. See module docs for the rationale.
#[derive(Default)]
pub(crate) struct StatefulCache {
    entries: HashMap<ElementId, Entry>,
}

/// One cached entry: the type id of the boxed value plus the boxed value
/// itself. Tracking the type id lets us detect (and gracefully recover from)
/// the case where the same element id is reused across two different
/// component types in successive renders.
struct Entry {
    type_id: TypeId,
    value: Box<dyn Any>,
}

impl std::fmt::Debug for StatefulCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StatefulCache")
            .field("len", &self.entries.len())
            .finish_non_exhaustive()
    }
}

impl StatefulCache {
    /// Construct an empty cache.
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Number of cached entries.
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    /// True if no entries are cached.
    #[allow(dead_code)]
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Borrow a cached value by id and type, or insert one constructed by
    /// `init` and return a borrow to that.
    ///
    /// If an entry exists at `id` but has a different type than `T`, it is
    /// replaced with a fresh `T` built from `init`. This keeps spec authors
    /// (and LLMs) honest about id reuse without panicking when they aren't.
    pub(crate) fn get_or_insert_with<T, F>(&mut self, id: &ElementId, init: F) -> &mut T
    where
        T: 'static,
        F: FnOnce() -> T,
    {
        let needs_replace = self
            .entries
            .get(id)
            .map(|e| e.type_id != TypeId::of::<T>())
            .unwrap_or(true);

        if needs_replace {
            self.entries.insert(
                id.clone(),
                Entry {
                    type_id: TypeId::of::<T>(),
                    value: Box::new(init()),
                },
            );
        }

        // Both branches above leave a `T`-typed entry in the map; the
        // `expect` is unreachable in normal use.
        self.entries
            .get_mut(id)
            .expect("entry just inserted")
            .value
            .downcast_mut::<T>()
            .expect("entry type checked above")
    }

    /// Borrow an existing cached value by id and type.
    ///
    /// Returns `None` if the id is absent or the cached entry is of a
    /// different type. Most renderers should prefer
    /// [`Self::get_or_insert_with`]; this is exposed for tooling and tests.
    #[allow(dead_code)]
    pub(crate) fn get<T: 'static>(&self, id: &ElementId) -> Option<&T> {
        self.entries
            .get(id)
            .filter(|e| e.type_id == TypeId::of::<T>())
            .and_then(|e| e.value.downcast_ref::<T>())
    }

    /// Drop every cached entry whose id is not in `live_ids`.
    ///
    /// The renderer calls this after walking a spec with the set of element
    /// ids it actually visited, evicting state for elements that have been
    /// removed from the spec. This is the equivalent of React's effect
    /// cleanup on unmount.
    pub(crate) fn retain(&mut self, live_ids: &HashSet<ElementId>) {
        self.entries.retain(|id, _| live_ids.contains(id));
    }

    /// Drop every cached entry. Useful when the spec is replaced wholesale
    /// and the host wants to discard sub-entity state along with it.
    #[allow(dead_code)]
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inserts_and_returns_value() {
        let mut cache = StatefulCache::new();
        let id: ElementId = "x".to_string();

        let v = cache.get_or_insert_with::<i32, _>(&id, || 42);
        assert_eq!(*v, 42);
        *v = 7;

        let v = cache
            .get_or_insert_with::<i32, _>(&id, || panic!("init must not run when entry exists"));
        assert_eq!(*v, 7);
    }

    #[test]
    fn replaces_on_type_mismatch() {
        let mut cache = StatefulCache::new();
        let id: ElementId = "x".to_string();

        cache.get_or_insert_with::<i32, _>(&id, || 1);
        let v = cache.get_or_insert_with::<String, _>(&id, || "hello".to_string());
        assert_eq!(v, "hello");

        // The old i32 was evicted; a fresh i32 is built on next access.
        let v = cache.get_or_insert_with::<i32, _>(&id, || 99);
        assert_eq!(*v, 99);
    }

    #[test]
    fn get_returns_typed_borrow() {
        let mut cache = StatefulCache::new();
        let id: ElementId = "x".to_string();
        cache.get_or_insert_with::<i32, _>(&id, || 5);

        assert_eq!(cache.get::<i32>(&id), Some(&5));
        assert_eq!(cache.get::<String>(&id), None);
        assert_eq!(cache.get::<i32>(&"missing".to_string()), None);
    }

    #[test]
    fn retain_evicts_missing_ids() {
        let mut cache = StatefulCache::new();
        cache.get_or_insert_with::<i32, _>(&"a".to_string(), || 1);
        cache.get_or_insert_with::<i32, _>(&"b".to_string(), || 2);
        cache.get_or_insert_with::<i32, _>(&"c".to_string(), || 3);
        assert_eq!(cache.len(), 3);

        let live: HashSet<ElementId> = ["a".to_string(), "c".to_string()].into_iter().collect();
        cache.retain(&live);

        assert_eq!(cache.len(), 2);
        assert!(cache.get::<i32>(&"a".to_string()).is_some());
        assert!(cache.get::<i32>(&"b".to_string()).is_none());
        assert!(cache.get::<i32>(&"c".to_string()).is_some());
    }

    #[test]
    fn clear_drops_all() {
        let mut cache = StatefulCache::new();
        cache.get_or_insert_with::<i32, _>(&"a".to_string(), || 1);
        cache.get_or_insert_with::<i32, _>(&"b".to_string(), || 2);
        assert_eq!(cache.len(), 2);

        cache.clear();
        assert!(cache.is_empty());
    }
}
