//! Data contracts for explicit issue operations.
//!
//! These types do not select work, acquire ownership, configure harnesses, or perform I/O.
//! Live integrations are supplied separately; no provider is enabled by importing this module.

pub mod backlog;
pub mod beads;
pub mod budget;
pub mod classification;
mod config;
mod contracts;
mod credentials;
mod declaration;
pub mod gitea;
pub mod github;
pub mod gitlab;
pub mod http;
pub mod integrations;
pub mod linear;
pub mod process;
mod rest;

pub use config::*;
pub use contracts::*;
pub use credentials::*;
pub use declaration::*;
