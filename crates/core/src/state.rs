//! State model: a `serde_json::Value` accessed via JSON Pointer paths.
//!
//! The state model is the source of truth for `$state` lookups and the target
//! of `setState` actions. It deliberately uses `serde_json::Value` (rather than
//! a typed struct) because:
//!
//! - The shape of state is open-ended and LLM-driven
//! - It serializes/deserializes trivially for persistence and devtools
//! - JSON Pointer (`/form/country`) is the natural addressing scheme
//!
//! In the renderer crate, this type is wrapped in an `Entity<StateModel>` so
//! changes can drive re-renders via `cx.notify()`.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

/// Errors produced while reading or mutating the state model.
#[derive(Debug, Error)]
pub enum StateError {
    /// The supplied path was not a valid JSON Pointer.
    #[error("invalid JSON pointer `{0}`: {1}")]
    InvalidPointer(String, String),

    /// The path resolved partway but the final segment was missing.
    #[error("path `{0}` not found in state")]
    NotFound(String),

    /// A parent segment of the path was a scalar (or wrong type) and could
    /// not be descended into without clobbering it.
    #[error("cannot assign into `{0}`: parent is not an object or array")]
    InvalidParent(String),
}

/// A renderer-agnostic state container.
///
/// Holds an arbitrary `serde_json::Value` (typically an object) and exposes
/// JSON-Pointer-based read and write operations. The path syntax follows
/// RFC 6901: `""` is the root, `/foo/bar` descends through nested objects
/// and arrays, and `~0` / `~1` are escapes for `~` / `/` in keys.
///
/// ```
/// use json_gpui_core::state::StateModel;
/// use serde_json::json;
///
/// let mut state = StateModel::new(json!({ "user": { "name": "Ada" } }));
/// assert_eq!(state.get("/user/name"), Some(&json!("Ada")));
///
/// state.set("/user/name", json!("Grace")).unwrap();
/// assert_eq!(state.get("/user/name"), Some(&json!("Grace")));
///
/// state.set("/user/age", json!(36)).unwrap();
/// assert_eq!(state.get("/user/age"), Some(&json!(36)));
/// ```
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StateModel {
    root: Value,
}

impl StateModel {
    /// Create a new state model with the given root value.
    pub fn new(root: Value) -> Self {
        Self { root }
    }

    /// Alias for [`StateModel::new`], kept for ergonomic parity with `From<Value>`.
    pub fn from_value(root: Value) -> Self {
        Self::new(root)
    }

    /// Create an empty state model (root is `{}`).
    pub fn empty() -> Self {
        Self {
            root: Value::Object(Default::default()),
        }
    }

    /// Borrow the root value.
    pub fn root(&self) -> &Value {
        &self.root
    }

    /// Mutably borrow the root value. Prefer [`set`](Self::set) for path-based
    /// updates; use this only when you need wholesale replacement.
    pub fn root_mut(&mut self) -> &mut Value {
        &mut self.root
    }

    /// Replace the entire state with a new value.
    pub fn replace(&mut self, value: Value) {
        self.root = value;
    }

    /// Read a value by JSON Pointer.
    ///
    /// An empty pointer (`""`) returns the root. Returns `None` if the path
    /// does not resolve.
    pub fn get(&self, path: &str) -> Option<&Value> {
        if path.is_empty() {
            return Some(&self.root);
        }
        let tokens = parse_pointer(path).ok()?;
        let mut cursor = &self.root;
        for tok in &tokens {
            cursor = match cursor {
                Value::Object(map) => map.get(tok)?,
                Value::Array(arr) => {
                    let idx: usize = tok.parse().ok()?;
                    arr.get(idx)?
                }
                _ => return None,
            };
        }
        Some(cursor)
    }

    /// Read a value by JSON Pointer, returning a clone.
    pub fn get_cloned(&self, path: &str) -> Option<Value> {
        self.get(path).cloned()
    }

    /// Set a value at the given JSON Pointer, creating intermediate objects
    /// as needed.
    ///
    /// - Empty pointer (`""`) replaces the root.
    /// - Object segments that don't exist are created as empty objects.
    /// - Array segments must already exist; this implementation does not
    ///   auto-grow arrays.
    pub fn set(&mut self, path: &str, value: Value) -> Result<(), StateError> {
        if path.is_empty() {
            self.root = value;
            return Ok(());
        }

        let tokens =
            parse_pointer(path).map_err(|e| StateError::InvalidPointer(path.to_string(), e))?;

        let (last, parents) = match tokens.split_last() {
            Some(split) => split,
            None => {
                self.root = value;
                return Ok(());
            }
        };

        let mut cursor: &mut Value = &mut self.root;
        for tok in parents {
            // Promote non-object/array cursors to objects so we can descend.
            if !cursor.is_object() && !cursor.is_array() {
                *cursor = Value::Object(Default::default());
            }

            cursor = match cursor {
                Value::Object(map) => map
                    .entry(tok.clone())
                    .or_insert_with(|| Value::Object(Default::default())),
                Value::Array(arr) => {
                    let idx: usize = tok
                        .parse()
                        .map_err(|_| StateError::InvalidParent(path.to_string()))?;
                    arr.get_mut(idx)
                        .ok_or_else(|| StateError::NotFound(path.to_string()))?
                }
                _ => return Err(StateError::InvalidParent(path.to_string())),
            };
        }

        match cursor {
            Value::Object(map) => {
                map.insert(last.clone(), value);
                Ok(())
            }
            Value::Array(arr) => {
                let idx: usize = last
                    .parse()
                    .map_err(|_| StateError::InvalidParent(path.to_string()))?;
                if idx < arr.len() {
                    arr[idx] = value;
                    Ok(())
                } else {
                    Err(StateError::NotFound(path.to_string()))
                }
            }
            other => {
                // Promote a scalar leaf parent to an object and insert.
                let mut map = serde_json::Map::new();
                map.insert(last.clone(), value);
                *other = Value::Object(map);
                Ok(())
            }
        }
    }

    /// Remove a value at the given JSON Pointer. Returns the removed value if
    /// any. Empty pointer (`""`) clears the root to `null`.
    pub fn remove(&mut self, path: &str) -> Result<Option<Value>, StateError> {
        if path.is_empty() {
            let prev = std::mem::replace(&mut self.root, Value::Null);
            return Ok(Some(prev));
        }

        let tokens =
            parse_pointer(path).map_err(|e| StateError::InvalidPointer(path.to_string(), e))?;

        let (last, parents) = match tokens.split_last() {
            Some(split) => split,
            None => {
                let prev = std::mem::replace(&mut self.root, Value::Null);
                return Ok(Some(prev));
            }
        };

        let mut cursor: &mut Value = &mut self.root;
        for tok in parents {
            cursor = match cursor {
                Value::Object(map) => match map.get_mut(tok) {
                    Some(v) => v,
                    None => return Ok(None),
                },
                Value::Array(arr) => {
                    let idx: usize = tok
                        .parse()
                        .map_err(|_| StateError::InvalidParent(path.to_string()))?;
                    match arr.get_mut(idx) {
                        Some(v) => v,
                        None => return Ok(None),
                    }
                }
                _ => return Ok(None),
            };
        }

        match cursor {
            Value::Object(map) => Ok(map.remove(last)),
            Value::Array(arr) => {
                let idx: usize = last
                    .parse()
                    .map_err(|_| StateError::InvalidParent(path.to_string()))?;
                if idx < arr.len() {
                    Ok(Some(arr.remove(idx)))
                } else {
                    Ok(None)
                }
            }
            _ => Ok(None),
        }
    }

    /// Returns true if the given path resolves to a value.
    pub fn contains(&self, path: &str) -> bool {
        self.get(path).is_some()
    }
}

impl From<Value> for StateModel {
    fn from(root: Value) -> Self {
        Self::new(root)
    }
}

/// Parse an RFC 6901 JSON Pointer into its decoded reference tokens.
///
/// Implemented inline (rather than via `jsonptr`) so that the core crate
/// stays decoupled from any specific pointer library version. The token
/// strings returned here are already unescaped (`~0` -> `~`, `~1` -> `/`).
fn parse_pointer(path: &str) -> Result<Vec<String>, String> {
    if path.is_empty() {
        return Ok(Vec::new());
    }
    if !path.starts_with('/') {
        return Err(format!(
            "JSON pointer must be empty or start with `/` (got `{path}`)"
        ));
    }
    let mut tokens = Vec::new();
    for raw in path[1..].split('/') {
        let mut decoded = String::with_capacity(raw.len());
        let mut chars = raw.chars();
        while let Some(ch) = chars.next() {
            if ch == '~' {
                match chars.next() {
                    Some('0') => decoded.push('~'),
                    Some('1') => decoded.push('/'),
                    Some(other) => return Err(format!("invalid escape `~{other}` in pointer")),
                    None => return Err("dangling `~` at end of pointer".into()),
                }
            } else {
                decoded.push(ch);
            }
        }
        tokens.push(decoded);
    }
    Ok(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn read_root_and_paths() {
        let s = StateModel::new(json!({
            "form": { "country": "US", "errors": [] },
            "count": 3,
        }));

        assert_eq!(
            s.get(""),
            Some(&json!({
                "form": { "country": "US", "errors": [] },
                "count": 3,
            }))
        );
        assert_eq!(s.get("/form/country"), Some(&json!("US")));
        assert_eq!(s.get("/count"), Some(&json!(3)));
        assert_eq!(s.get("/missing"), None);
    }

    #[test]
    fn read_array_index() {
        let s = StateModel::new(json!({ "items": ["a", "b", "c"] }));
        assert_eq!(s.get("/items/0"), Some(&json!("a")));
        assert_eq!(s.get("/items/2"), Some(&json!("c")));
        assert_eq!(s.get("/items/9"), None);
    }

    #[test]
    fn pointer_escapes_are_decoded() {
        let s = StateModel::new(json!({ "a/b": { "c~d": 1 } }));
        assert_eq!(s.get("/a~1b/c~0d"), Some(&json!(1)));
    }

    #[test]
    fn set_creates_intermediate_objects() {
        let mut s = StateModel::empty();
        s.set("/a/b/c", json!(42)).unwrap();
        assert_eq!(s.get("/a/b/c"), Some(&json!(42)));
    }

    #[test]
    fn set_overwrites_existing_value() {
        let mut s = StateModel::new(json!({ "x": 1 }));
        s.set("/x", json!(2)).unwrap();
        assert_eq!(s.get("/x"), Some(&json!(2)));
    }

    #[test]
    fn set_into_existing_array_index() {
        let mut s = StateModel::new(json!({ "items": ["a", "b", "c"] }));
        s.set("/items/1", json!("B")).unwrap();
        assert_eq!(s.get("/items/1"), Some(&json!("B")));
    }

    #[test]
    fn set_with_empty_path_replaces_root() {
        let mut s = StateModel::new(json!({ "a": 1 }));
        s.set("", json!({ "b": 2 })).unwrap();
        assert_eq!(s.get("/b"), Some(&json!(2)));
        assert_eq!(s.get("/a"), None);
    }

    #[test]
    fn set_into_array_out_of_bounds_errors() {
        let mut s = StateModel::new(json!({ "items": ["a"] }));
        let err = s.set("/items/5", json!("z")).unwrap_err();
        assert!(matches!(err, StateError::NotFound(_)));
    }

    #[test]
    fn remove_returns_previous_value() {
        let mut s = StateModel::new(json!({ "a": { "b": 1 } }));
        let prev = s.remove("/a/b").unwrap();
        assert_eq!(prev, Some(json!(1)));
        assert_eq!(s.get("/a/b"), None);
        assert_eq!(s.get("/a"), Some(&json!({})));
    }

    #[test]
    fn remove_missing_path_returns_none() {
        let mut s = StateModel::new(json!({ "a": 1 }));
        assert_eq!(s.remove("/missing").unwrap(), None);
    }

    #[test]
    fn contains_reflects_presence() {
        let s = StateModel::new(json!({ "a": null }));
        assert!(s.contains("/a"));
        assert!(!s.contains("/b"));
    }

    #[test]
    fn invalid_pointer_errors_on_set() {
        let mut s = StateModel::empty();
        let err = s.set("no-leading-slash", json!(1)).unwrap_err();
        assert!(matches!(err, StateError::InvalidPointer(_, _)));
    }

    #[test]
    fn invalid_pointer_returns_none_on_get() {
        let s = StateModel::new(json!({ "a": 1 }));
        assert_eq!(s.get("no-leading-slash"), None);
    }
}
