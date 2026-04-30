//! `json-gpui-core` — renderer-agnostic primitives for `json-gpui`.
//!
//! This crate intentionally has no `gpui` dependency. It defines the shared
//! data layer used by every renderer crate:
//!
//! - [`spec`] — the on-the-wire JSON shape (`Spec`, `Element`, `ElementId`).
//! - [`catalog`] — typed [`ComponentDef`](catalog::ComponentDef) +
//!   [`ActionDef`](catalog::ActionDef) registry of names → JSON Schema + docs.
//! - [`state`] — a [`StateModel`](state::StateModel) backed by
//!   `serde_json::Value` plus JSON Pointer reads and writes.
//! - [`expr`] — evaluator for the `$state` / `$cond` / `$template` /
//!   `$computed` dynamic-prop expressions.
//! - [`action`] — the [`ActionEmitter`](action::ActionEmitter) trait and
//!   helpers for dispatching named actions.
//! - [`prompt`] — turns a [`Catalog`](catalog::Catalog) into an LLM system
//!   prompt that constrains the model to the catalog's contract.
//! - [`patch`] — minimal JSON patch ops used by the streaming compiler.
//! - [`error`] — shared error types.
//!
//! ## Why a separate core crate?
//!
//! Splitting `json-gpui-core` from the GPUI renderer crate exists so that:
//!
//! - Specs can be parsed, validated, diffed, and snapshot-tested headlessly.
//! - Codegen, fuzzers, MCP servers, and CLI tooling can depend on the data
//!   layer alone, without paying the `gpui` compile cost.
//! - GPUI-isms (entities, windows, contexts) stay out of the JSON contract.
//!
//! ## Stability
//!
//! 🚧 Pre-alpha. Public types and module layout may change before `0.1`.

#![deny(rust_2018_idioms)]
#![warn(missing_debug_implementations)]

pub mod action;
pub mod catalog;
pub mod error;
pub mod expr;
pub mod patch;
pub mod prompt;
pub mod spec;
pub mod state;

/// Common imports for downstream crates.
///
/// Renderer crates and host applications are expected to glob-import this:
///
/// ```
/// use json_gpui_core::prelude::*;
/// ```
pub mod prelude {
    pub use crate::action::{
        ActionEmitter, EmitterHandle, NoopEmitter, NotifyLevel, NotifyParams, SetStateParams,
    };
    pub use crate::catalog::{ActionDef, Catalog, CatalogBuilder, ComponentDef};
    pub use crate::error::{Error, Result};
    pub use crate::expr::{ComputedFns, EvalError, EvalReport, Evaluator};
    pub use crate::spec::{Element, ElementId, Spec, WatchHandler};
    pub use crate::state::{StateError, StateModel};
}
