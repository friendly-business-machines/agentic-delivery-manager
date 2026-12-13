//! Inert compiling registration pattern, not a shell/CLI/frontend.
use agentic_delivery_manager::{
    adapters::{
        command::{self, CommandDriver, CommandOptions},
        journal::AdapterJournal,
        preparation::ConfiguredPreparation,
        profiles::AdapterRegistry,
        scope::ExecutionScope,
    },
    runner::records::Result,
};
use std::sync::Arc;
/// Supply actual approved executable/cwd/environment identities and command grants
/// in ConfiguredPreparation. Preflight the ENTIRE graph before using the registry.
pub fn register_commands(
    journal: Arc<AdapterJournal>,
    scope: Arc<dyn ExecutionScope>,
    preparation: Arc<ConfiguredPreparation>,
    host: String,
) -> Result<(AdapterRegistry, CommandDriver)> {
    let driver = CommandDriver::new(journal, scope, preparation, host, CommandOptions::default())?;
    let mut registry = AdapterRegistry::default();
    registry.register(command::profile(), Arc::new(driver.clone()))?;
    // Retain this driver. After runner shutdown and ServiceOwner::close, await
    // driver.close even if earlier cleanup failed; surface unresolved identities.
    Ok((registry, driver))
}
fn main() {} // Never constructs a scope, opens a journal or executes anything.
