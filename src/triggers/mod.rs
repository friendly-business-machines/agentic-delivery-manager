//! Explicit workflow starting points. Definitions are inert; activation is opt-in.
pub mod catalog;
mod context;
mod definitions;
pub mod discovery;
pub mod foreground;
pub mod observations;
pub mod polling;
pub mod startup;
mod stop;
pub use context::*;
pub use definitions::*;
pub(crate) use definitions::{explicit_backlog, explicit_triggers};
pub use stop::StopHandle;
