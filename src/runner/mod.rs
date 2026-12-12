//! Explicitly constructed execution library; never initialized by factory validation.
mod coordinator;
pub mod fakes;
pub mod ports;
pub mod records;
mod reducer;

pub use coordinator::{Handle, Options, Runner, Status};
