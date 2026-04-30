//! Component implementations for the standard pack.
//!
//! Each submodule defines:
//!
//! - A typed `Props` struct deriving [`serde::Deserialize`] and
//!   [`schemars::JsonSchema`].
//! - A `render` function with the signature expected by
//!   [`json_gpui::RegistryBuilder::register`].
//! - A short `description` string used by the catalog prompt.
//! - A `register` function that registers the module's components onto an
//!   in-progress [`json_gpui::RegistryBuilder`].
//!
//! Submodules are grouped by category (layout, text, etc.) rather than one
//! file per component. Within each module, individual components are
//! self-contained: forking or overriding one is a matter of replacing the
//! single `register::<P, _>(...)` call in [`register_all`].

use json_gpui::RegistryBuilder;

pub mod alert;
pub mod button;
pub mod display;
pub mod form;
pub mod input;
pub mod layout;
pub mod navigation;
pub mod text;

/// Register every component in the standard pack onto the given builder.
///
/// Called by [`crate::standard_builder`]. Exposed publicly so consumers
/// who want fine-grained control over the registry — for example, to
/// register only a subset of components, or to interleave their own
/// components between the standard ones — can call into individual module
/// `register` functions directly:
///
/// ```ignore
/// use json_gpui::registry;
/// use json_gpui_component::components;
///
/// let builder = registry();
/// let builder = components::layout::register(builder);
/// let builder = components::text::register(builder);
/// // ...add custom components here, then continue with the rest...
/// let builder = components::button::register(builder);
/// let builder = components::alert::register(builder);
/// let registry = builder.build();
/// ```
///
/// ## v0.2 component groups
///
/// - [`layout`] — `Card`, `VStack`, `HStack`, `Spacer`, `Divider`.
/// - [`text`] — `Label`, `Heading`.
/// - [`button`] — `Button`.
/// - [`alert`] — `Alert`.
/// - [`form`] — `Checkbox`, `Switch`, `Slider`. Stateful where needed.
/// - [`input`] — `Input` (single- and multi-line text editor).
/// - [`display`] — `Markdown`, `Progress`.
/// - [`navigation`] — `Tabs`.
pub fn register_all(builder: RegistryBuilder) -> RegistryBuilder {
    let builder = layout::register(builder);
    let builder = text::register(builder);
    let builder = button::register(builder);
    let builder = alert::register(builder);
    let builder = form::register(builder);
    let builder = input::register(builder);
    let builder = display::register(builder);
    navigation::register(builder)
}
