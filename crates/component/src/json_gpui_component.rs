//! `json-gpui-component` — batteries-included component pack for `json-gpui`.
//!
//! This crate is the GPUI counterpart to `@json-render/shadcn`: it wraps a
//! curated subset of [`gpui_component`] widgets behind typed `Props` structs
//! and exposes them as a pre-built [`Registry`](json_gpui::Registry) so that
//! downstream applications can render LLM-generated specs without writing any
//! component glue themselves.
//!
//! ## Usage
//!
//! ```ignore
//! use json_gpui::SpecView;
//! use json_gpui_component::standard_registry;
//!
//! let registry = standard_registry();
//! // ... cx.new(|cx| SpecView::new(spec, registry, window, cx))
//! ```
//!
//! ## Forking
//!
//! The standard registry is intentionally a single function call so it's
//! trivial to fork. Either:
//!
//! - Take [`standard_registry`] verbatim and add custom components on top via
//!   [`json_gpui::RegistryBuilder::register`], **or**
//! - Use [`standard_builder`] to get the `RegistryBuilder` itself and chain
//!   your own components into it before `.build()`.
//!
//! Each component lives in its own module under [`components`] with a
//! `Props` struct (deriving [`serde::Deserialize`] and [`schemars::JsonSchema`])
//! and a `render` function. Re-registering a name overrides the default, so
//! you can swap individual components without re-implementing the rest.
//!
//! ## v0.1 components
//!
//! The initial component set is deliberately small. Each component is a
//! stateless widget — stateful components like `Input` and `Select` are
//! deferred to v0.2 alongside the per-element-id stateful cache in
//! [`json_gpui::SpecView`].
//!
//! - `Label` — a single line of text
//! - `Heading` — a heading with size variants (`h1`..`h4`)
//! - `Button` — a clickable button that emits a named action
//! - `Card` — a bordered container with an optional title
//! - `Alert` — a status callout (info / success / warning / error)
//! - `VStack` — vertical flex container
//! - `HStack` — horizontal flex container
//!
//! ## Stability
//!
//! 🚧 Pre-alpha. Component names, prop shapes, and JSON schemas may change
//! before `0.1`. Treat this crate as the reference design rather than a
//! stable contract until the workspace hits `0.1`.

#![warn(missing_debug_implementations)]

pub mod components;

use json_gpui::{Registry, RegistryBuilder, registry};

/// Build the standard registry as a `RegistryBuilder` so callers can extend
/// it before finalizing.
///
/// ```ignore
/// use json_gpui_component::standard_builder;
///
/// let registry = standard_builder()
///     .register::<MyCustomProps, _>("MyCustom", "My custom component", my_render)
///     .build();
/// ```
pub fn standard_builder() -> RegistryBuilder {
    let builder = registry();
    components::register_all(builder)
}

/// Build the standard registry, finalized.
///
/// Equivalent to `standard_builder().build()`. Use this when you don't need
/// to add custom components on top of the standard pack.
///
/// ```ignore
/// use json_gpui_component::standard_registry;
///
/// let registry = standard_registry();
/// ```
pub fn standard_registry() -> std::sync::Arc<Registry> {
    std::sync::Arc::new(standard_builder().build())
}

/// Re-export [`json_gpui`] so consumers can import the renderer crate
/// transitively. Most apps will pull `json_gpui` in directly anyway, but
/// this means a single `use json_gpui_component::*;` is enough to get
/// started.
pub use json_gpui;
