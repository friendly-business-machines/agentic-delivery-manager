//! Compiling embedding pattern, not an `adm run` command. Main does nothing.
//! The host supplies real reviewed adapters, authority/credential references,
//! identity approvals and a conformant execution-scope provider. No unsafe default.
use agentic_delivery_manager::{
    adapters::{
        environment::EnvironmentPreparation,
        host::HostIdentityVerifier,
        journal::AdapterJournal,
        pi::{
            driver::{PiDriver, PiOptions},
            profile::PiRpcProfile,
        },
        preflight::{LiveConfiguration, PreparedWorkflow, prepare_live},
        preparation::ConfiguredPreparation,
        profiles::AdapterRegistry,
        scope::ExecutionScope,
        service::{ServiceOptions, ServiceOwner, ServicePort},
        skills::{MaterializationLimits, materialize_workflow},
    },
    run_store::RunStore,
    runner::records::Result,
};
use std::sync::Arc;
pub type Register = Box<
    dyn FnOnce(
            Arc<ConfiguredPreparation>,
            Arc<AdapterJournal>,
            Arc<dyn ExecutionScope>,
        ) -> Result<AdapterRegistry>
        + Send,
>;
/// The host retains the returned driver and awaits `driver.close()` AFTER runner
/// shutdown and `ServiceOwner::close`, including error paths. Construction is inert.
pub fn pi_registry(
    context: Arc<ConfiguredPreparation>,
    journal: Arc<AdapterJournal>,
    scope: Arc<dyn ExecutionScope>,
    host: String,
    options: PiOptions,
) -> Result<(AdapterRegistry, PiDriver)> {
    let driver = PiDriver::new(journal, scope, context, host, options)?;
    let mut registry = AdapterRegistry::default();
    registry.register(
        PiRpcProfile::baseline().adapter_profile()?,
        Arc::new(driver.clone()),
    )?;
    Ok((registry, driver))
}
pub struct Inputs {
    pub journal: Arc<AdapterJournal>, // explicitly create for pristine live use OR reopen expected evidence
    pub configuration: LiveConfiguration,
    pub environments: Arc<EnvironmentPreparation>,
    pub identities: Arc<dyn HostIdentityVerifier>,
    pub scope: Arc<dyn ExecutionScope>,
    pub register: Register, // construct concrete ports only; no effectful work
}
pub struct Prepared {
    pub port: ServicePort,
    pub owner: ServiceOwner,
    pub workflow: Arc<PreparedWorkflow>, // retain for explicit replacement-writer rebind
    pub journal: Arc<AdapterJournal>,
}
pub async fn prepare(store: &RunStore, inputs: Inputs) -> Result<Prepared> {
    // These are captured bytes, never source reloading or skill-script execution.
    let resources = materialize_workflow(
        store.directory(),
        &store.view().header,
        MaterializationLimits::default(),
    )
    .await?;
    let context = Arc::new(
        ConfiguredPreparation::new(
            Arc::new(store.view().header.clone()),
            resources,
            inputs.environments,
            inputs.identities,
        )
        .await?,
    );
    let registry = Arc::new((inputs.register)(
        context.clone(),
        inputs.journal.clone(),
        inputs.scope.clone(),
    )?);
    let workflow = Arc::new(
        prepare_live(
            store,
            inputs.journal.clone(),
            registry,
            Some(inputs.scope),
            context,
            inputs.configuration,
        )
        .await?,
    );
    let (port, owner) = ServicePort::spawn(workflow.clone(), ServiceOptions::default())?;
    // Pass Arc::new(port.clone()) to the existing Runner::spawn; no second scheduler.
    // On replacement: workflow.rebind_writer(&replacement_store).await? before
    // dispatch. This is not resume. On shutdown, await the runner AND owner.close,
    // surface uncertain operations, and separately await the store close observer.
    Ok(Prepared {
        port,
        owner,
        workflow,
        journal: inputs.journal,
    })
}
fn main() {} // Default builds/tests do not install, authenticate or prompt anything.
