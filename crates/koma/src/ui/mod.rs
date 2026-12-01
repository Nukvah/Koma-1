//! The rebuilt UI (milestone U, docs/ui-progress.md), to the Afterglow
//! design pages in docs/UI.
//!
//! Pages are rendered on the server with maud templates, checked when the
//! code compiles; each screen adds its own script modules for what is
//! interactive. Screens replace the prototype's ([`crate::html`]) one at a
//! time.

pub mod admin;
pub mod assets;
pub mod epub;
pub mod gate;
pub mod icons;
pub mod library;
pub mod organise;
pub mod page;
pub mod parts;
pub mod reader;
pub mod search;
pub mod series;
pub mod settings;
pub mod shell;
pub mod theme;

pub use theme::Theme;
