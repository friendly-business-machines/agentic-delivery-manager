//! Repository-defined delivery factory loading and validation.
//!
//! The runner library uses explicit ports; production execution adapters remain separate.

pub mod adapters;
pub mod decisions;
pub mod diagnostic;
pub mod evaluation;
mod factory_wire;
pub mod issues;
pub mod loader;
pub mod model;
pub mod run_store;
pub mod runner;
pub mod sources;
pub mod triggers;
pub mod validation;

pub use loader::{load_factory, load_factory_with_limits};
