//! Minimal `json-gpui` example.
//!
//! Opens a window and renders a hardcoded JSON spec — a `Card` containing
//! a heading, a stateful form (`Input` + `Switch` + `Slider`), a live
//! `Markdown` block bound to the same state, and two buttons. The spec
//! relies on the v0.2 features that landed alongside it:
//!
//! - **Stateful component caching** keeps the `Input`/`Slider` GPUI
//!   sub-entities alive across re-renders.
//! - **Two-way state binding** via the `state_path` prop on form widgets
//!   plus `$state` / `$template` reads on the surrounding views.
//! - **Visibility short-circuiting** hides the success banner until the
//!   user has filled in their name.
//! - **Watchers** fire a host-side action whenever the slider value
//!   changes, so you can see the dispatch trail in stdout.
//! - **Built-in `notify` / `clearNotifications` actions** raise and
//!   dismiss native toasts directly from the spec — no host wiring
//!   required. The `Notifications` switch fires `notify` on every
//!   toggle via a watcher (with a dynamic `$cond` message), and the
//!   `Clear toasts` button uses `clearNotifications` to wipe the list.
//!
//! ```bash
//! cargo run -p hello
//! ```
//!
//! ## What this demonstrates
//!
//! - Building a registry from `json-gpui-component`'s standard pack.
//! - Constructing a `Spec` from JSON.
//! - Mounting a `SpecView` as the first-level view inside a `Root`.
//! - Wiring an action handler that receives names emitted from spec
//!   `on_click` / `on_change` props.
//! - Pre-seeding the [`StateModel`] before the view is mounted so initial
//!   reads have stable values.
//!
//! ## What this does NOT demonstrate (deferred to later examples)
//!
//! - Streaming partial specs (see future `examples/stream`).
//! - LLM integration (see future `examples/chat`).

use gpui::{Application, KeyBinding, WindowOptions, actions, prelude::*};
use gpui_component::Root;
use json_gpui::{Spec, SpecView};
use json_gpui_component::standard_registry;

actions!(hello, [Quit]);

/// Initial spec rendered when the window opens.
///
/// Layout:
///
/// ```text
///  ┌──────────────────────────────────────────────────────┐
///  │  Generative UI for GPUI                              │
///  │                                                      │
///  │  This view was rendered from a JSON spec…            │
///  │                                                      │
///  │  ┌── Form ──────────────────────────────────────┐    │
///  │  │  Your name                                   │    │
///  │  │  [ Input bound to /form/name              ]  │    │
///  │  │                                              │    │
///  │  │  Send notifications  [ Switch on/off ]       │    │
///  │  │                                              │    │
///  │  │  Volume (0–100): 42                          │    │
///  │  │  ━━━━━━━━━━━━━━━━━●━━━━━━━━━━━━━━━━━━━━━━━━ │    │
///  │  └──────────────────────────────────────────────┘    │
///  │                                                      │
///  │  ╭ Markdown bound to /form/name (hidden initially) ╮ │
///  │  │ # Hi, ${name}!                                  │ │
///  │  │ Your current volume is ${volume}%.              │ │
///  │  ╰─────────────────────────────────────────────────╯ │
///  │                                                      │
///  │  [ Reset ]  [ Submit ]                               │
///  └──────────────────────────────────────────────────────┘
/// ```
const HELLO_SPEC: &str = r##"
{
  "root": "card",
  "elements": {
    "card": {
      "type": "Card",
      "props": { "title": "Welcome to json-gpui", "padding": "lg", "gap": "md" },
      "children": ["heading", "blurb", "form", "greeting", "buttons"]
    },
    "heading": {
      "type": "Heading",
      "props": { "text": "Generative UI for GPUI", "level": "h1" }
    },
    "blurb": {
      "type": "Label",
      "props": {
        "text": "This view was rendered from a JSON spec. Fill in the form to see two-way state binding in action."
      }
    },

    "form": {
      "type": "Card",
      "props": { "padding": "md", "gap": "md" },
      "children": ["name-label", "name-input", "switch-row", "volume-row", "slider"]
    },

    "name-label": {
      "type": "Label",
      "props": { "text": "Your name" }
    },
    "name-input": {
      "type": "Input",
      "props": {
        "placeholder": "Type something",
        "value": { "$state": "/form/name" },
        "state_path": "/form/name",
        "on_submit": "submit"
      }
    },

    "switch-row": {
      "type": "HStack",
      "props": { "gap": "sm", "align": "center" },
      "children": ["switch", "switch-label"]
    },
    "switch": {
      "type": "Switch",
      "props": {
        "checked": { "$state": "/form/notify" },
        "state_path": "/form/notify",
        "on_change": "notify_changed"
      },
      "watch": {
        "/form/notify": {
          "action": "notify",
          "params": {
            "level": "info",
            "title": "Notifications",
            "id": "notify-pref",
            "message": {
              "$cond": { "$state": "/form/notify" },
              "$then": "Notifications enabled",
              "$else": "Notifications disabled"
            }
          }
        }
      }
    },
    "switch-label": {
      "type": "Label",
      "props": {
        "text": {
          "$cond": { "$state": "/form/notify" },
          "$then": "Notifications: on",
          "$else": "Notifications: off"
        }
      }
    },

    "volume-row": {
      "type": "HStack",
      "props": { "gap": "sm", "align": "center" },
      "children": ["volume-label"]
    },
    "volume-label": {
      "type": "Label",
      "props": {
        "text": { "$template": "Volume: ${/form/volume}" }
      }
    },
    "slider": {
      "type": "Slider",
      "props": {
        "min": 0,
        "max": 100,
        "step": 1,
        "value": { "$state": "/form/volume" },
        "state_path": "/form/volume"
      },
      "watch": {
        "/form/volume": { "action": "volume_watch", "params": { "v": { "$state": "/form/volume" } } }
      }
    },

    "greeting": {
      "type": "Card",
      "props": { "padding": "md", "gap": "sm" },
      "visible": [{ "$state": "/form/name" }],
      "children": ["greeting-md"]
    },
    "greeting-md": {
      "type": "Markdown",
      "props": {
        "source": {
          "$template": "# Hi, ${/form/name}!\n\nYour current volume is **${/form/volume}%**.\n\nNotifications are ${/form/notify}."
        }
      }
    },

    "buttons": {
      "type": "HStack",
      "props": { "gap": "sm" },
      "children": ["btn-reset", "btn-clear-toasts", "btn-submit"]
    },
    "btn-reset": {
      "type": "Button",
      "props": { "label": "Reset", "variant": "ghost", "on_click": "reset" }
    },
    "btn-clear-toasts": {
      "type": "Button",
      "props": {
        "label": "Clear toasts",
        "variant": "ghost",
        "on_click": "clearNotifications"
      }
    },
    "btn-submit": {
      "type": "Button",
      "props": { "label": "Submit", "variant": "primary", "on_click": "submit" }
    }
  }
}
"##;

fn main() {
    let app = Application::new();

    app.run(move |cx| {
        // This must be called before using any GPUI Component features.
        gpui_component::init(cx);

        // Standard cmd-q to quit.
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.on_action(|_: &Quit, cx| cx.quit());

        let registry = standard_registry();
        let spec: Spec = serde_json::from_str(HELLO_SPEC).expect("hardcoded spec parses");

        cx.spawn(async move |cx| {
            cx.open_window(WindowOptions::default(), |window, cx| {
                let view = cx.new(|cx| {
                    let view = SpecView::new(spec, registry, window, cx);

                    // Pre-seed the state model so the first render has
                    // stable values for `$state` reads. The `setState`
                    // action wired up below will overwrite these as the
                    // user interacts with the form.
                    view.state().update(cx, |state, _| {
                        let _ = state.set("/form/name", serde_json::Value::String(String::new()));
                        let _ = state.set("/form/notify", serde_json::Value::Bool(true));
                        let _ = state.set(
                            "/form/volume",
                            serde_json::Value::Number(serde_json::Number::from(42)),
                        );
                    });

                    // Capture the state entity outside the action handler.
                    // Reading `cx.entity()` from inside the handler would
                    // panic, since `SpecView::dispatch_action` invokes the
                    // handler while `SpecView` itself is already being
                    // updated (re-entrant borrow).
                    let state_entity = view.state().clone();

                    view.on_action(move |name, params, _window, cx| match name {
                        // Reset the form by writing directly into the
                        // [`StateModel`] entity. The view's `cx.observe`
                        // subscription on the state entity picks the
                        // change up and triggers a re-render automatically.
                        "reset" => {
                            state_entity.update(cx, |state, cx| {
                                let _ = state
                                    .set("/form/name", serde_json::Value::String(String::new()));
                                let _ = state.set("/form/notify", serde_json::Value::Bool(true));
                                let _ = state.set(
                                    "/form/volume",
                                    serde_json::Value::Number(serde_json::Number::from(42)),
                                );
                                cx.notify();
                            });
                        }
                        // Every other action falls through to a stdout
                        // log so you can see the dispatch trail when
                        // interacting with the form. In a real app this
                        // would route to your agent / state store / etc.
                        other => {
                            println!("[hello] action `{other}` with params {params}");
                        }
                    })
                });

                cx.new(|cx| Root::new(view, window, cx))
            })
            .expect("failed to open window");
        })
        .detach();

        cx.activate(true);
    });
}
