//! Action dispatch primitives.
//!
//! Components rendered from a spec don't know about the host application — they
//! only know how to emit a *named action* with optional JSON parameters. The
//! host application supplies an [`ActionEmitter`] implementation that decides
//! what those names mean (route to an agent, run a closure, dispatch a typed
//! GPUI action, send to a channel, etc.).
//!
//! This crate stays renderer-agnostic, so [`ActionEmitter`] is the thinnest
//! possible interface: a name, a `serde_json::Value` of params, returning
//! nothing. Renderers and host apps layer richer ergonomics on top.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// Convenience alias for the JSON parameters carried alongside an action name.
pub type ActionParams = serde_json::Value;

/// A handler that components invoke when an action is triggered.
///
/// Implementations are typically held inside an [`Arc`] (see [`EmitterHandle`])
/// so they can be cloned cheaply into closures captured by event handlers on
/// rendered elements.
pub trait ActionEmitter: Send + Sync + 'static {
    /// Dispatch an action by name.
    ///
    /// `params` is whatever JSON the component chose to pass along (often
    /// [`serde_json::Value::Null`] for parameter-less actions). Implementations
    /// should treat unknown action names as a no-op (or log) rather than
    /// panic — specs are LLM-generated and may reference actions that no
    /// longer exist.
    fn emit(&self, name: &str, params: &ActionParams);
}

/// A cheaply cloneable handle to an [`ActionEmitter`].
///
/// This is the type renderers actually pass around. Cloning it is `O(1)`.
#[derive(Clone)]
pub struct EmitterHandle(Arc<dyn ActionEmitter>);

impl EmitterHandle {
    /// Wrap an emitter in a cloneable handle.
    pub fn new<E: ActionEmitter>(emitter: E) -> Self {
        Self(Arc::new(emitter))
    }

    /// Wrap an already-`Arc`-ed emitter.
    pub fn from_arc(emitter: Arc<dyn ActionEmitter>) -> Self {
        Self(emitter)
    }

    /// Construct a handle from a closure.
    pub fn from_fn<F>(f: F) -> Self
    where
        F: Fn(&str, &ActionParams) + Send + Sync + 'static,
    {
        Self::new(f)
    }

    /// Dispatch an action with no parameters.
    pub fn emit(&self, name: &str) {
        self.0.emit(name, &serde_json::Value::Null);
    }

    /// Dispatch an action with the given JSON parameters.
    pub fn emit_with(&self, name: &str, params: &ActionParams) {
        self.0.emit(name, params);
    }

    /// Access the underlying trait object.
    pub fn as_emitter(&self) -> &dyn ActionEmitter {
        &*self.0
    }
}

impl std::fmt::Debug for EmitterHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EmitterHandle").finish_non_exhaustive()
    }
}

impl<F> ActionEmitter for F
where
    F: Fn(&str, &ActionParams) + Send + Sync + 'static,
{
    fn emit(&self, name: &str, params: &ActionParams) {
        (self)(name, params)
    }
}

/// An emitter that does nothing.
///
/// Useful as a default in tests, headless tooling, and `Default` impls where
/// you need a concrete emitter but don't care what it does.
#[derive(Default, Clone, Copy, Debug)]
pub struct NoopEmitter;

impl ActionEmitter for NoopEmitter {
    fn emit(&self, _name: &str, _params: &ActionParams) {}
}

/// Built-in action name for mutating the state model from a spec.
///
/// Components can wire a `Pressable` or `Button` to:
///
/// ```json
/// { "action": "setState", "actionParams": { "statePath": "/activeTab", "value": "home" } }
/// ```
///
/// The renderer intercepts this name before dispatching to a user-provided
/// emitter so that built-in state mutations don't require host-side wiring.
pub const SET_STATE_ACTION: &str = "setState";

/// Parameters accepted by the built-in [`SET_STATE_ACTION`] handler.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetStateParams {
    /// JSON Pointer (RFC 6901) into the state model, for example `"/form/country"`.
    #[serde(rename = "statePath")]
    pub state_path: String,
    /// The value to write at that path.
    pub value: serde_json::Value,
}

/// Built-in action name for pushing a toast notification from a spec.
///
/// Components wire this through any action prop (typically `on_click`):
///
/// ```json
/// {
///   "type": "Button",
///   "props": {
///     "label": "Save",
///     "on_click": "notify",
///     "actionParams": {
///       "level": "success",
///       "title": "Saved",
///       "message": "Your changes have been saved."
///     }
///   }
/// }
/// ```
///
/// The renderer intercepts this name (just like [`SET_STATE_ACTION`])
/// and routes the call to the host window's notification list, so the
/// LLM can surface non-blocking feedback without any host-side wiring.
///
/// See [`NotifyParams`] for the accepted parameter shape.
pub const NOTIFY_ACTION: &str = "notify";

/// Built-in action name for clearing every active toast notification.
///
/// Takes no parameters. Wire it through any action prop:
///
/// ```json
/// {
///   "type": "Button",
///   "props": { "label": "Dismiss all", "on_click": "clearNotifications" }
/// }
/// ```
pub const CLEAR_NOTIFICATIONS_ACTION: &str = "clearNotifications";

/// Severity level for the built-in [`NOTIFY_ACTION`] handler.
///
/// Mirrors the variants of `gpui_component::notification::NotificationType`
/// so a one-liner match in the renderer is sufficient. The `Default` is
/// `Info`, matching the upstream `Notification::new()` neutral default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotifyLevel {
    /// Neutral informational toast. (Default.)
    #[default]
    Info,
    /// Positive / success state, typically green.
    Success,
    /// Warning state, typically yellow/amber.
    Warning,
    /// Error / destructive state, typically red.
    Error,
}

/// Parameters accepted by the built-in [`NOTIFY_ACTION`] handler.
///
/// All fields except `message` are optional. Unknown fields are ignored
/// by `serde` so future additions stay backward-compatible.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NotifyParams {
    /// Severity level. Defaults to [`NotifyLevel::Info`] when omitted.
    #[serde(default)]
    pub level: NotifyLevel,

    /// Optional title, rendered above the message in a heavier weight.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,

    /// Body text. Required — a notification with no message is dropped
    /// by the renderer rather than displayed as a blank toast.
    pub message: String,

    /// Whether the toast should auto-dismiss after a short delay.
    /// Defaults to `true`. Set `false` for sticky notifications that
    /// require an explicit close click.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autohide: Option<bool>,

    /// Optional stable id. When provided, a later `notify` action with
    /// the same id replaces the previous toast instead of stacking a new
    /// one — useful for "save succeeded" / "save failed" updates that
    /// should occupy the same slot. Renderer-side this maps onto
    /// `Notification::id1::<NotifyKind>(id)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// Catalog-level metadata for a host-defined action.
///
/// Re-exported from [`crate::catalog::ActionDef`]. Defined here too as a
/// convenience for consumers who only need the action types and don't want to
/// pull in the full catalog module.
pub use crate::catalog::ActionDef;

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn closure_implements_action_emitter() {
        let count = Arc::new(AtomicUsize::new(0));
        let count_clone = count.clone();

        let handle = EmitterHandle::from_fn(move |_name, _params| {
            count_clone.fetch_add(1, Ordering::SeqCst);
        });

        handle.emit("ping");
        handle.emit_with("pong", &serde_json::json!({ "x": 1 }));

        assert_eq!(count.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn noop_emitter_does_not_panic() {
        let handle = EmitterHandle::new(NoopEmitter);
        handle.emit("anything");
        handle.emit_with("anything-else", &serde_json::json!({ "y": 2 }));
    }

    #[test]
    fn from_arc_round_trip() {
        let count = Arc::new(AtomicUsize::new(0));
        let count_clone = count.clone();
        let arc: Arc<dyn ActionEmitter> = Arc::new(move |_name: &str, _params: &ActionParams| {
            count_clone.fetch_add(1, Ordering::SeqCst);
        });
        let handle = EmitterHandle::from_arc(arc);
        handle.emit("a");
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn set_state_params_round_trip() {
        let raw = serde_json::json!({
            "statePath": "/active/tab",
            "value": "home",
        });
        let parsed: SetStateParams = serde_json::from_value(raw.clone()).unwrap();
        assert_eq!(parsed.state_path, "/active/tab");
        assert_eq!(parsed.value, serde_json::json!("home"));
        assert_eq!(serde_json::to_value(&parsed).unwrap(), raw);
    }

    #[test]
    fn notify_params_minimal_round_trip() {
        let raw = serde_json::json!({ "message": "Saved." });
        let parsed: NotifyParams = serde_json::from_value(raw).unwrap();
        assert_eq!(parsed.message, "Saved.");
        assert_eq!(parsed.level, NotifyLevel::Info);
        assert!(parsed.title.is_none());
        assert!(parsed.autohide.is_none());
        assert!(parsed.id.is_none());
    }

    #[test]
    fn notify_params_full_round_trip() {
        let raw = serde_json::json!({
            "level": "error",
            "title": "Build failed",
            "message": "3 type errors in src/main.rs",
            "autohide": false,
            "id": "build-status",
        });
        let parsed: NotifyParams = serde_json::from_value(raw.clone()).unwrap();
        assert_eq!(parsed.level, NotifyLevel::Error);
        assert_eq!(parsed.title.as_deref(), Some("Build failed"));
        assert_eq!(parsed.message, "3 type errors in src/main.rs");
        assert_eq!(parsed.autohide, Some(false));
        assert_eq!(parsed.id.as_deref(), Some("build-status"));
        assert_eq!(serde_json::to_value(&parsed).unwrap(), raw);
    }

    #[test]
    fn notify_level_unknown_variant_rejected() {
        let raw = serde_json::json!({ "level": "fatal", "message": "x" });
        let result: Result<NotifyParams, _> = serde_json::from_value(raw);
        assert!(result.is_err());
    }

    #[test]
    fn notify_action_constants_match_strings() {
        assert_eq!(NOTIFY_ACTION, "notify");
        assert_eq!(CLEAR_NOTIFICATIONS_ACTION, "clearNotifications");
    }
}
