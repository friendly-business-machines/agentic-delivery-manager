//! Repository-defined delivery factory loading and validation.
//!
//! Delivery scheduling and harness execution are separate, future layers.

pub mod decisions;
pub mod diagnostic;
pub mod evaluation;
pub mod loader;
pub mod model;
pub mod sources;
pub mod validation;

pub use loader::{load_factory, load_factory_with_limits};
