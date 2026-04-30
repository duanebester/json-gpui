//! Minimal JSON patch operations used by the streaming compiler.
//!
//! When a [`Spec`](crate::spec::Spec) is being constructed incrementally from
//! an LLM stream, we want to express *what changed* between two snapshots so
//! consumers (devtools, the renderer, persistence layers) can react to deltas
//! instead of re-walking the entire tree.
//!
//! This module is deliberately small. It is **not** a full RFC 6902
//! implementation — it covers only the operations the streaming compiler
//! actually emits, in a shape that's friendly to GPUI consumers:
//!
//! - [`PatchOp::SetRoot`] — the spec's `root` id changed
//! - [`PatchOp::UpsertElement`] — an element was added or replaced
//! - [`PatchOp::RemoveElement`] — an element was removed
//! - [`PatchOp::SetProps`] — an element's `props` value was replaced
//! - [`PatchOp::SetChildren`] — an element's `children` list was replaced
//!
//! Higher-level libraries (e.g. `json-gpui-stream`, planned) emit these and
//! the renderer applies them. Hand-written specs typically don't use this.
//!
//! For more granular prop-level diffing, downstream code can run any standard
//! JSON-pointer-based patch over the resolved props object; this module
//! intentionally stops at the element boundary, where keying is stable.

use serde::{Deserialize, Serialize};

use crate::spec::{Element, ElementId, Spec};

/// A single patch operation against a [`Spec`].
///
/// The variants are tagged with an `op` discriminator so the wire format is
/// stable and inspectable in devtools without reflection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum PatchOp {
    /// Replace the spec's `root` id.
    SetRoot {
        /// New root element id. Must reference an existing element after the
        /// full patch batch is applied.
        id: ElementId,
    },

    /// Insert a new element, or replace an existing element with the same id.
    UpsertElement {
        /// Element id to upsert at.
        id: ElementId,
        /// Element payload.
        element: Element,
    },

    /// Remove an element by id. No-op if the id does not exist.
    RemoveElement {
        /// Element id to remove.
        id: ElementId,
    },

    /// Replace just the `props` of an existing element.
    ///
    /// Errors are silent — if `id` does not exist the op is dropped, since
    /// streaming patches may legally arrive out of order with their owning
    /// element.
    SetProps {
        /// Element id whose props are being replaced.
        id: ElementId,
        /// New props value (raw, may contain dynamic-prop expressions).
        props: serde_json::Value,
    },

    /// Replace just the `children` list of an existing element.
    SetChildren {
        /// Element id whose children list is being replaced.
        id: ElementId,
        /// New ordered child id list.
        children: Vec<ElementId>,
    },
}

impl PatchOp {
    /// Apply this op to `spec` in place.
    ///
    /// Returns `true` if the spec was modified, `false` for no-ops (e.g.
    /// removing an id that doesn't exist, or setting props on a missing
    /// element). Intentionally never errors: streaming patches arrive in
    /// best-effort order and downstream code is expected to be tolerant.
    pub fn apply(&self, spec: &mut Spec) -> bool {
        match self {
            PatchOp::SetRoot { id } => {
                if &spec.root == id {
                    return false;
                }
                spec.root = id.clone();
                true
            }
            PatchOp::UpsertElement { id, element } => {
                spec.elements.insert(id.clone(), element.clone());
                true
            }
            PatchOp::RemoveElement { id } => spec.elements.remove(id).is_some(),
            PatchOp::SetProps { id, props } => match spec.elements.get_mut(id) {
                Some(el) => {
                    el.props = props.clone();
                    true
                }
                None => false,
            },
            PatchOp::SetChildren { id, children } => match spec.elements.get_mut(id) {
                Some(el) => {
                    el.children = children.clone();
                    true
                }
                None => false,
            },
        }
    }
}

/// An ordered batch of patch operations.
///
/// Batches are emitted by the streaming compiler at every commit boundary
/// (typically: when enough JSON has been seen to safely materialize a new
/// element). Apply them in order via [`apply_batch`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PatchBatch {
    /// Ops in apply order.
    pub ops: Vec<PatchOp>,
}

impl PatchBatch {
    /// Create an empty batch.
    pub fn new() -> Self {
        Self::default()
    }

    /// Append an op to the batch.
    pub fn push(&mut self, op: PatchOp) {
        self.ops.push(op);
    }

    /// Number of ops in this batch.
    pub fn len(&self) -> usize {
        self.ops.len()
    }

    /// Returns true if this batch has no ops.
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// Apply every op in this batch in order. Returns the number of ops that
    /// actually mutated `spec`.
    pub fn apply(&self, spec: &mut Spec) -> usize {
        self.ops.iter().filter(|op| op.apply(spec)).count()
    }
}

impl FromIterator<PatchOp> for PatchBatch {
    fn from_iter<I: IntoIterator<Item = PatchOp>>(iter: I) -> Self {
        Self {
            ops: iter.into_iter().collect(),
        }
    }
}

impl IntoIterator for PatchBatch {
    type Item = PatchOp;
    type IntoIter = std::vec::IntoIter<PatchOp>;

    fn into_iter(self) -> Self::IntoIter {
        self.ops.into_iter()
    }
}

/// Apply an ordered batch of ops to `spec`. Convenience wrapper around
/// [`PatchBatch::apply`].
pub fn apply_batch(spec: &mut Spec, batch: &PatchBatch) -> usize {
    batch.apply(spec)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashMap;

    fn fixture() -> Spec {
        Spec {
            root: "a".to_string(),
            elements: HashMap::from([(
                "a".to_string(),
                Element::new("Card", json!({ "title": "Hi" })).child("b"),
            )]),
        }
    }

    #[test]
    fn upsert_inserts_new_element() {
        let mut spec = fixture();
        let op = PatchOp::UpsertElement {
            id: "b".into(),
            element: Element::new("Button", json!({ "label": "Go" })),
        };
        assert!(op.apply(&mut spec));
        assert_eq!(spec.get("b").unwrap().type_name, "Button");
    }

    #[test]
    fn upsert_replaces_existing_element() {
        let mut spec = fixture();
        let op = PatchOp::UpsertElement {
            id: "a".into(),
            element: Element::new("VStack", json!({})),
        };
        assert!(op.apply(&mut spec));
        assert_eq!(spec.get("a").unwrap().type_name, "VStack");
    }

    #[test]
    fn remove_missing_id_is_noop() {
        let mut spec = fixture();
        let op = PatchOp::RemoveElement { id: "z".into() };
        assert!(!op.apply(&mut spec));
    }

    #[test]
    fn set_props_on_missing_element_is_noop() {
        let mut spec = fixture();
        let op = PatchOp::SetProps {
            id: "missing".into(),
            props: json!({ "x": 1 }),
        };
        assert!(!op.apply(&mut spec));
    }

    #[test]
    fn set_children_replaces_list() {
        let mut spec = fixture();
        let op = PatchOp::SetChildren {
            id: "a".into(),
            children: vec!["x".into(), "y".into()],
        };
        assert!(op.apply(&mut spec));
        assert_eq!(
            spec.get("a").unwrap().children,
            vec!["x".to_string(), "y".to_string()]
        );
    }

    #[test]
    fn set_root_to_same_id_is_noop() {
        let mut spec = fixture();
        let op = PatchOp::SetRoot { id: "a".into() };
        assert!(!op.apply(&mut spec));
    }

    #[test]
    fn batch_applies_in_order_and_counts_mutations() {
        let mut spec = fixture();
        let batch = PatchBatch {
            ops: vec![
                PatchOp::UpsertElement {
                    id: "b".into(),
                    element: Element::new("Button", json!({ "label": "Go" })),
                },
                // No-op: removing an id we never inserted.
                PatchOp::RemoveElement { id: "z".into() },
                PatchOp::SetRoot { id: "b".into() },
            ],
        };
        assert_eq!(batch.apply(&mut spec), 2);
        assert_eq!(spec.root, "b");
        assert!(spec.elements.contains_key("b"));
    }

    #[test]
    fn patch_op_round_trips_through_json() {
        let op = PatchOp::SetProps {
            id: "a".into(),
            props: json!({ "title": "T" }),
        };
        let serialized = serde_json::to_value(&op).unwrap();
        assert_eq!(serialized["op"], "set_props");
        let parsed: PatchOp = serde_json::from_value(serialized).unwrap();
        assert_eq!(parsed, op);
    }
}
