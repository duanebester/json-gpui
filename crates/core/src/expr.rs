//! Dynamic prop expression evaluator.
//!
//! Any value in a `Spec`'s element props (or `visible` array) can be either a
//! literal JSON value, or one of a small set of expression objects that are
//! resolved against a [`StateModel`] before being handed to a component
//! renderer.
//!
//! Supported forms (mirroring `vercel-labs/json-render`):
//!
//! - `{ "$state": "/path/to/value" }` — read a value from the state model via
//!   JSON Pointer.
//! - `{ "$cond": <condition>, "$then": <value>, "$else": <value> }` — evaluate
//!   `$cond` to a boolean and pick a branch. The condition is itself an
//!   expression that resolves to a boolean, with one extra shorthand: an
//!   object containing `eq`, `neq`, `gt`, `gte`, `lt`, or `lte` performs the
//!   corresponding comparison against the resolved left-hand value.
//! - `{ "$template": "Hello, ${/user/name}!" }` — interpolate state values
//!   into a string. Supports nested `${...}` lookups.
//! - `{ "$computed": "fn_name", "args": { ... } }` — invoke a host-registered
//!   function with the resolved args and return its result.
//!
//! Anything that isn't one of these objects is returned as-is (recursing into
//! nested objects/arrays so that, for example, a style object containing a
//! `$state` lookup for `color` is resolved correctly).
//!
//! The evaluator is intentionally pure: it borrows a [`StateModel`] and a set
//! of [`ComputedFns`], never mutates state, and never panics on malformed
//! input. Bad expressions resolve to `null` and are reported via [`EvalError`]
//! when callers ask for diagnostics.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value;
use thiserror::Error;

use crate::state::StateModel;

/// Convenience alias used in public re-exports. See [`Evaluator::resolve`].
pub type Expr = Value;

/// A function callable from a `$computed` expression.
///
/// The function receives the already-resolved `args` value (i.e. any nested
/// expressions have been evaluated before invocation) and returns a JSON
/// value. Returning [`Value::Null`] is fine; returning an error surfaces in
/// the evaluator's diagnostics but the resulting prop value is still `null`.
pub type ComputedFn = dyn Fn(&Value) -> Result<Value, EvalError> + Send + Sync + 'static;

/// Registry of `$computed` functions, keyed by name.
#[derive(Default, Clone)]
pub struct ComputedFns {
    fns: Arc<HashMap<String, Arc<ComputedFn>>>,
}

impl std::fmt::Debug for ComputedFns {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ComputedFns")
            .field("len", &self.fns.len())
            .finish()
    }
}

impl ComputedFns {
    pub fn new() -> Self {
        Self::default()
    }

    /// Build a new `ComputedFns` with `name` registered to `f`.
    pub fn with<F>(self, name: impl Into<String>, f: F) -> Self
    where
        F: Fn(&Value) -> Result<Value, EvalError> + Send + Sync + 'static,
    {
        let mut map: HashMap<String, Arc<ComputedFn>> = (*self.fns).clone();
        map.insert(name.into(), Arc::new(f));
        Self { fns: Arc::new(map) }
    }

    /// Look up a registered function by name.
    pub fn get(&self, name: &str) -> Option<&Arc<ComputedFn>> {
        self.fns.get(name)
    }

    /// Number of registered functions.
    pub fn len(&self) -> usize {
        self.fns.len()
    }

    pub fn is_empty(&self) -> bool {
        self.fns.is_empty()
    }
}

/// Errors produced while evaluating an expression.
///
/// Evaluation never panics; on error the resulting value is `Value::Null` and
/// the error is collected into a [`EvalReport`] when callers opt in via
/// [`Evaluator::resolve_with_report`].
#[derive(Debug, Error, Clone)]
pub enum EvalError {
    #[error("invalid JSON pointer: {0}")]
    InvalidPointer(String),

    #[error("template parse error: unterminated `${{` at position {0}")]
    UnterminatedInterpolation(usize),

    #[error("`$cond` expression is missing `$then`/`$else` branch")]
    MissingBranch,

    #[error("`$computed` is missing or not a string in: {0}")]
    BadComputedName(String),

    #[error("unknown `$computed` function: {0}")]
    UnknownComputedFn(String),

    #[error("computed function `{name}` failed: {source}")]
    ComputedFnFailed {
        name: String,
        #[source]
        source: Box<EvalError>,
    },

    #[error("comparison operands are not comparable")]
    Incomparable,

    #[error("custom: {0}")]
    Custom(String),
}

impl EvalError {
    pub fn custom(msg: impl Into<String>) -> Self {
        Self::Custom(msg.into())
    }
}

/// Diagnostics gathered while evaluating an expression tree.
#[derive(Debug, Default, Clone)]
pub struct EvalReport {
    pub errors: Vec<EvalError>,
}

impl EvalReport {
    pub fn is_empty(&self) -> bool {
        self.errors.is_empty()
    }

    pub fn push(&mut self, err: EvalError) {
        self.errors.push(err);
    }
}

/// Pure expression evaluator.
///
/// Borrowed from a [`StateModel`] snapshot and a [`ComputedFns`] registry.
/// Resolving an expression never mutates state.
#[derive(Debug)]
pub struct Evaluator<'a> {
    state: &'a StateModel,
    computed: &'a ComputedFns,
}

impl<'a> Evaluator<'a> {
    pub fn new(state: &'a StateModel, computed: &'a ComputedFns) -> Self {
        Self { state, computed }
    }

    /// Resolve an arbitrary value, recursing into nested objects/arrays.
    ///
    /// Errors are silently absorbed; bad sub-expressions become `null` in the
    /// output. Use [`Self::resolve_with_report`] to collect diagnostics.
    pub fn resolve(&self, value: &Value) -> Value {
        let mut report = EvalReport::default();
        self.resolve_into(value, &mut report)
    }

    /// Resolve a value, returning the evaluated tree along with collected
    /// diagnostics.
    pub fn resolve_with_report(&self, value: &Value) -> (Value, EvalReport) {
        let mut report = EvalReport::default();
        let out = self.resolve_into(value, &mut report);
        (out, report)
    }

    /// Resolve a value to a boolean, used by `visible` arrays and `$cond`
    /// conditions.
    ///
    /// Falsy values: `false`, `null`, `0`, empty string, empty array/object.
    /// Truthy values: everything else.
    pub fn resolve_bool(&self, value: &Value) -> bool {
        let mut report = EvalReport::default();
        let resolved = self.resolve_into(value, &mut report);
        truthy(&resolved)
    }

    fn resolve_into(&self, value: &Value, report: &mut EvalReport) -> Value {
        match value {
            Value::Object(map) => {
                if let Some(v) = self.try_resolve_expression(map, report) {
                    return v;
                }
                let mut out = serde_json::Map::with_capacity(map.len());
                for (k, v) in map {
                    out.insert(k.clone(), self.resolve_into(v, report));
                }
                Value::Object(out)
            }
            Value::Array(items) => {
                Value::Array(items.iter().map(|v| self.resolve_into(v, report)).collect())
            }
            other => other.clone(),
        }
    }

    /// Returns `Some(value)` if `map` is one of the recognized expression
    /// shapes; `None` if it should be recursed as a plain object.
    fn try_resolve_expression(
        &self,
        map: &serde_json::Map<String, Value>,
        report: &mut EvalReport,
    ) -> Option<Value> {
        if let Some(ptr) = map.get("$state") {
            return Some(self.resolve_state(ptr, report));
        }
        if map.contains_key("$cond") {
            return Some(self.resolve_cond(map, report));
        }
        if let Some(template) = map.get("$template") {
            return Some(self.resolve_template(template, report));
        }
        if let Some(name) = map.get("$computed") {
            return Some(self.resolve_computed(name, map.get("args"), report));
        }
        None
    }

    fn resolve_state(&self, ptr: &Value, report: &mut EvalReport) -> Value {
        let pointer = match ptr {
            Value::String(s) => s.as_str(),
            other => {
                report.push(EvalError::InvalidPointer(other.to_string()));
                return Value::Null;
            }
        };
        match self.state.get(pointer) {
            Some(v) => v.clone(),
            None => Value::Null,
        }
    }

    fn resolve_cond(&self, map: &serde_json::Map<String, Value>, report: &mut EvalReport) -> Value {
        let cond = map.get("$cond").cloned().unwrap_or(Value::Null);
        let resolved_cond = self.resolve_condition(&cond, report);
        let branch_key = if resolved_cond { "$then" } else { "$else" };
        match map.get(branch_key) {
            Some(branch) => self.resolve_into(branch, report),
            None => {
                report.push(EvalError::MissingBranch);
                Value::Null
            }
        }
    }

    /// Resolve a `$cond` condition, which may be:
    ///
    /// - any expression that resolves to a truthy/falsy value
    /// - an object with both a left-hand value (via `$state` or literal) and
    ///   a comparison operator (`eq`, `neq`, `gt`, `gte`, `lt`, `lte`)
    fn resolve_condition(&self, cond: &Value, report: &mut EvalReport) -> bool {
        if let Value::Object(map) = cond {
            const OPS: &[&str] = &["eq", "neq", "gt", "gte", "lt", "lte"];
            let op = OPS.iter().find(|k| map.contains_key(**k)).copied();
            if let Some(op) = op {
                let lhs = if let Some(s) = map.get("$state") {
                    self.resolve_state(s, report)
                } else if let Some(v) = map.get("value") {
                    self.resolve_into(v, report)
                } else {
                    Value::Null
                };
                let rhs = self.resolve_into(map.get(op).unwrap_or(&Value::Null), report);
                return apply_comparison(op, &lhs, &rhs).unwrap_or_else(|| {
                    report.push(EvalError::Incomparable);
                    false
                });
            }
        }
        let resolved = self.resolve_into(cond, report);
        truthy(&resolved)
    }

    fn resolve_template(&self, template: &Value, report: &mut EvalReport) -> Value {
        let s = match template {
            Value::String(s) => s,
            other => return self.resolve_into(other, report),
        };
        match interpolate(s, self.state) {
            Ok(out) => Value::String(out),
            Err(e) => {
                report.push(e);
                Value::String(s.clone())
            }
        }
    }

    fn resolve_computed(
        &self,
        name: &Value,
        args: Option<&Value>,
        report: &mut EvalReport,
    ) -> Value {
        let name_str = match name {
            Value::String(s) => s.clone(),
            other => {
                report.push(EvalError::BadComputedName(other.to_string()));
                return Value::Null;
            }
        };
        let resolved_args = args
            .map(|a| self.resolve_into(a, report))
            .unwrap_or(Value::Null);
        match self.computed.get(&name_str) {
            Some(f) => match f(&resolved_args) {
                Ok(v) => v,
                Err(source) => {
                    report.push(EvalError::ComputedFnFailed {
                        name: name_str,
                        source: Box::new(source),
                    });
                    Value::Null
                }
            },
            None => {
                report.push(EvalError::UnknownComputedFn(name_str));
                Value::Null
            }
        }
    }
}

/// Convenience top-level entry point: resolve `value` against `state` with no
/// `$computed` functions registered.
pub fn evaluate(value: &Value, state: &StateModel) -> Value {
    let computed = ComputedFns::new();
    Evaluator::new(state, &computed).resolve(value)
}

/// Truthiness rules for `$cond` and `visible`.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(false),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn apply_comparison(op: &str, lhs: &Value, rhs: &Value) -> Option<bool> {
    match op {
        "eq" => Some(json_eq(lhs, rhs)),
        "neq" => Some(!json_eq(lhs, rhs)),
        "gt" => json_cmp(lhs, rhs).map(|o| o.is_gt()),
        "gte" => json_cmp(lhs, rhs).map(|o| o.is_ge()),
        "lt" => json_cmp(lhs, rhs).map(|o| o.is_lt()),
        "lte" => json_cmp(lhs, rhs).map(|o| o.is_le()),
        _ => None,
    }
}

/// Loose equality: numbers compare by f64 value; otherwise structural.
fn json_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => match (x.as_f64(), y.as_f64()) {
            (Some(xf), Some(yf)) => xf == yf,
            _ => x == y,
        },
        _ => a == b,
    }
}

fn json_cmp(a: &Value, b: &Value) -> Option<std::cmp::Ordering> {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64()?.partial_cmp(&y.as_f64()?),
        (Value::String(x), Value::String(y)) => Some(x.cmp(y)),
        (Value::Bool(x), Value::Bool(y)) => Some(x.cmp(y)),
        _ => None,
    }
}

/// Interpolate `${/json/pointer}` segments inside a string.
fn interpolate(template: &str, state: &StateModel) -> Result<String, EvalError> {
    let mut out = String::with_capacity(template.len());
    let bytes = template.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' && i + 1 < bytes.len() && bytes[i + 1] == b'{' {
            let start = i + 2;
            let close = template[start..]
                .find('}')
                .ok_or(EvalError::UnterminatedInterpolation(i))?;
            let pointer = &template[start..start + close];
            let value = state.get(pointer).map(stringify_value).unwrap_or_default();
            out.push_str(&value);
            i = start + close + 1;
        } else {
            // Push one UTF-8 char at a time to keep the string valid.
            let ch_end = next_char_boundary(template, i);
            out.push_str(&template[i..ch_end]);
            i = ch_end;
        }
    }
    Ok(out)
}

fn next_char_boundary(s: &str, i: usize) -> usize {
    let mut j = i + 1;
    while j < s.len() && !s.is_char_boundary(j) {
        j += 1;
    }
    j
}

fn stringify_value(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn state(v: Value) -> StateModel {
        StateModel::new(v)
    }

    #[test]
    fn resolves_state_pointer() {
        let s = state(json!({ "user": { "name": "Ada" } }));
        let computed = ComputedFns::new();
        let eval = Evaluator::new(&s, &computed);
        let out = eval.resolve(&json!({ "$state": "/user/name" }));
        assert_eq!(out, json!("Ada"));
    }

    #[test]
    fn missing_pointer_resolves_to_null() {
        let s = state(json!({}));
        let computed = ComputedFns::new();
        let eval = Evaluator::new(&s, &computed);
        let (out, report) = eval.resolve_with_report(&json!({ "$state": "/nope" }));
        assert_eq!(out, Value::Null);
        // Missing pointers resolve to null without a diagnostic; only invalid
        // pointers (non-string, malformed) raise errors.
        assert!(report.is_empty());
    }

    #[test]
    fn cond_picks_then_branch_when_truthy() {
        let s = state(json!({ "active": true }));
        let computed = ComputedFns::new();
        let eval = Evaluator::new(&s, &computed);
        let out = eval.resolve(&json!({
            "$cond": { "$state": "/active" },
            "$then": "yes",
            "$else": "no",
        }));
        assert_eq!(out, json!("yes"));
    }

    #[test]
    fn cond_with_eq_comparison() {
        let s = state(json!({ "tab": "home" }));
        let computed = ComputedFns::new();
        let eval = Evaluator::new(&s, &computed);
        let out = eval.resolve(&json!({
            "$cond": { "$state": "/tab", "eq": "home" },
            "$then": "home-icon",
            "$else": "home-outline",
        }));
        assert_eq!(out, json!("home-icon"));
    }

    #[test]
    fn cond_with_gt_comparison() {
        let s = state(json!({ "count": 7 }));
        let computed = ComputedFns::new();
        let eval = Evaluator::new(&s, &computed);
        let out = eval.resolve(&json!({
            "$cond": { "$state": "/count", "gt": 5 },
            "$then": "many",
            "$else": "few",
        }));
        assert_eq!(out, json!("many"));
    }

    #[test]
    fn template_interpolates_state_values() {
        let s = state(json!({ "user": { "name": "Ada" } }));
        let computed = ComputedFns::new();
        let eval = Evaluator::new(&s, &computed);
        let out = eval.resolve(&json!({ "$template": "Hello, ${/user/name}!" }));
        assert_eq!(out, json!("Hello, Ada!"));
    }

    #[test]
    fn template_handles_missing_pointer_as_empty() {
        let s = state(json!({}));
        let computed = ComputedFns::new();
        let eval = Evaluator::new(&s, &computed);
        let out = eval.resolve(&json!({ "$template": "Hi ${/missing}!" }));
        assert_eq!(out, json!("Hi !"));
    }

    #[test]
    fn computed_invokes_registered_fn() {
        let s = state(json!({ "n": 4 }));
        let computed = ComputedFns::new().with("double", |args| {
            let n = args.get("value").and_then(|v| v.as_i64()).unwrap_or(0);
            Ok(json!(n * 2))
        });
        let eval = Evaluator::new(&s, &computed);
        let out = eval.resolve(&json!({
            "$computed": "double",
            "args": { "value": { "$state": "/n" } },
        }));
        assert_eq!(out, json!(8));
    }

    #[test]
    fn unknown_computed_resolves_to_null_and_reports() {
        let s = state(json!({}));
        let computed = ComputedFns::new();
        let eval = Evaluator::new(&s, &computed);
        let (out, report) =
            eval.resolve_with_report(&json!({ "$computed": "missing", "args": {} }));
        assert_eq!(out, Value::Null);
        assert!(matches!(
            report.errors.as_slice(),
            [EvalError::UnknownComputedFn(_)]
        ));
    }

    #[test]
    fn nested_objects_recurse_through_expressions() {
        let s = state(json!({ "color": "red" }));
        let computed = ComputedFns::new();
        let eval = Evaluator::new(&s, &computed);
        let out = eval.resolve(&json!({
            "style": { "color": { "$state": "/color" }, "width": 10 },
        }));
        assert_eq!(out, json!({ "style": { "color": "red", "width": 10 } }));
    }

    #[test]
    fn evaluate_helper_works_without_computed_fns() {
        let s = state(json!({ "x": 1 }));
        let out = evaluate(&json!({ "$state": "/x" }), &s);
        assert_eq!(out, json!(1));
    }

    #[test]
    fn truthy_rules() {
        assert!(!truthy(&json!(null)));
        assert!(!truthy(&json!(false)));
        assert!(!truthy(&json!(0)));
        assert!(!truthy(&json!("")));
        assert!(!truthy(&json!([])));
        assert!(!truthy(&json!({})));
        assert!(truthy(&json!(true)));
        assert!(truthy(&json!(1)));
        assert!(truthy(&json!("x")));
        assert!(truthy(&json!([1])));
        assert!(truthy(&json!({"k": 1})));
    }
}
