//! `json-gpui` — the GPUI renderer for [`json_gpui_core`] specs.
//!
//! This crate turns a [`Spec`](json_gpui_core::spec::Spec) into a real
//! [`gpui`] view. It provides:
//!
//! - [`Registry`] — a map from component type names to render closures, built
//!   via [`RegistryBuilder::register::<P, _>`] which derives JSON Schemas
//!   from typed `Props` structs at registration time.
//! - [`SpecView`] — a [`gpui::Render`] implementation that walks a spec,
//!   resolves dynamic-prop expressions against a
//!   [`StateModel`](json_gpui_core::state::StateModel), and dispatches each
//!   element to its registered renderer.
//! - [`RenderCx`] — the per-render context handed to component renderers,
//!   carrying resolved props, already-rendered children, and an
//!   [`ActionDispatcher`] for routing user input back to the host.
//!
//! The crate intentionally pulls together the renderer-agnostic data layer
//! (re-exported from [`json_gpui_core`]) with the GPUI-specific machinery so
//! that downstream applications usually need to import only this one crate.
//!
//! ## Design notes
//!
//! - **Action dispatch is GPUI-native.** Components emit actions through an
//!   [`ActionDispatcher`] borrowed from `RenderCx`. The dispatcher closes
//!   over a `WeakEntity<SpecView>` and routes through GPUI's regular update
//!   path, so handlers always run with valid `&mut Window` and
//!   `&mut Context<SpecView>` borrows. This is intentionally *not* the same
//!   as [`json_gpui_core::action::EmitterHandle`], which is `Send + Sync`
//!   and suitable for headless tooling.
//! - **State lives in an `Entity<StateModel>`.** Dynamic-prop expressions
//!   (`$state`, `$cond`, `$template`, `$computed`) are evaluated against a
//!   snapshot of this entity right before each component renders. The view
//!   observes the state entity, so a `setState` action automatically
//!   triggers a re-render.
//! - **Stateful sub-entities (Input, Select, …) are deferred to v0.2.**
//!   v0.1 renders stateless components only. The `Registry` signature is
//!   already shaped to accept stateful renderers; the per-element-id stash
//!   that survives across renders is the next milestone.
//!
//! ## Example
//!
//! See `examples/hello` for a runnable end-to-end demo.
//!
//! ## Stability
//!
//! 🚧 Pre-alpha. Public types and module layout will change before `0.1`.

#![warn(missing_debug_implementations)]

mod cache;
mod context;
mod registry;
mod renderer;

// Re-export the entire core crate so consumers don't need a second `use`.
pub use json_gpui_core as core;
pub use json_gpui_core::prelude::*;

pub use context::{ActionDispatcher, RenderCx, StateCache};
pub use registry::{ComponentRenderer, Registry, RegistryBuilder, register, registry};
pub use renderer::{ActionHandler, EvalReportSink, SpecView};

/// Convenience prelude for downstream crates and applications.
///
/// ```
/// use json_gpui::prelude::*;
/// ```
pub mod prelude {
    pub use crate::context::{ActionDispatcher, RenderCx, StateCache};
    pub use crate::registry::{Registry, RegistryBuilder, register, registry};
    pub use crate::renderer::{ActionHandler, SpecView};
    pub use json_gpui_core::prelude::*;
}
