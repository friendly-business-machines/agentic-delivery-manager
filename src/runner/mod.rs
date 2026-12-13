//! Explicitly constructed execution library; never initialized by factory validation.
mod coordinator;
pub mod fakes;
pub mod issue_bindings;
pub mod issue_execution;
pub mod issue_files;
pub mod issue_preparation;
pub mod issue_reconciliation;
pub mod issue_records;
pub mod issue_results;
pub mod ports;
pub mod records;
mod reducer;

pub use coordinator::{Handle, Options, Runner, Status};
