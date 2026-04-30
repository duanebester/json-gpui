//! Error types for `json-gpui-core`.

use thiserror::Error;

/// Errors produced while resolving or evaluating a [`crate::spec::Spec`].
#[derive(Debug, Error)]
pub enum Error {
    /// A referenced element id was not present in the spec's `elements` map.
    #[error("element id `{0}` not found in spec")]
    UnknownElement(String),

    /// A cycle was detected while walking the element tree.
    #[error("cycle detected at element `{0}`")]
    Cycle(String),

    /// A component type name was not registered in the catalog/registry.
    #[error("unknown component type `{0}`")]
    UnknownComponent(String),

    /// An action name was emitted that no handler is registered for.
    #[error("unknown action `{0}`")]
    UnknownAction(String),

    /// A JSON pointer used in a `$state` / `$bindState` expression did not resolve.
    #[error("state pointer `{0}` did not resolve")]
    UnresolvedStatePointer(String),

    /// A `$template` string was malformed (e.g. unclosed `${...}`).
    #[error("invalid template `{template}`: {reason}")]
    InvalidTemplate {
        /// The offending template string.
        template: String,
        /// Human-readable explanation.
        reason: String,
    },

    /// A `$cond` expression could not be evaluated against the current state.
    #[error("invalid condition: {0}")]
    InvalidCondition(String),

    /// A `$computed` expression referenced a function not registered with the evaluator.
    #[error("unknown computed function `{0}`")]
    UnknownComputed(String),

    /// Props for a component failed to deserialize against the registered Rust type.
    #[error("failed to deserialize props for component `{component}`: {source}")]
    InvalidProps {
        /// The component type name from the spec.
        component: String,
        /// The underlying serde error.
        #[source]
        source: serde_json::Error,
    },

    /// A registry was asked to register a component name that already exists.
    #[error("component `{0}` is already registered")]
    DuplicateComponent(String),

    /// Wraps an underlying `serde_json` error encountered during spec parsing.
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

/// Convenience alias used across the crate.
pub type Result<T> = std::result::Result<T, Error>;
