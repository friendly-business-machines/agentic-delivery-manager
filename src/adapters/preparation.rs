//! Conformant composition of frozen resources, explicit authority/environment and
//! read-only host identity checks. It never installs or prompts a harness.
use super::{
    contracts::LaunchBinding,
    environment::EnvironmentPreparation,
    host::HostIdentityVerifier,
    preflight::PreparationVerifier,
    skills::{self, MaterializedSkills},
};
use crate::{
    model::Node,
    runner::{
        ports::PortFuture,
        records::{FrozenRun, Result},
    },
};
use std::sync::Arc;
pub struct ConfiguredPreparation {
    header: Arc<FrozenRun>,
    resources: MaterializedSkills,
    environments: Arc<EnvironmentPreparation>,
    identities: Arc<dyn HostIdentityVerifier>,
}
impl ConfiguredPreparation {
    pub async fn new(
        header: Arc<FrozenRun>,
        resources: MaterializedSkills,
        environments: Arc<EnvironmentPreparation>,
        identities: Arc<dyn HostIdentityVerifier>,
    ) -> Result<Self> {
        let frozen = header.clone();
        let expected = tokio::task::spawn_blocking(move || {
            frozen.validate()?;
            skills::workflow_selection_digest(&frozen)
        })
        .await
        .map_err(|_| "frozen resource binding worker failed")??;
        if &expected != resources.selection_digest() {
            return Err("materialized resources are not the selected frozen workflow union".into());
        }
        resources.verify().await?;
        Ok(Self {
            header,
            resources,
            environments,
            identities,
        })
    }
    pub fn header(&self) -> &FrozenRun {
        &self.header
    }
    pub fn resources(&self) -> &MaterializedSkills {
        &self.resources
    }
    pub fn environments(&self) -> &Arc<EnvironmentPreparation> {
        &self.environments
    }
    pub fn identities(&self) -> &Arc<dyn HostIdentityVerifier> {
        &self.identities
    }
}
impl PreparationVerifier for ConfiguredPreparation {
    fn verify(
        &self,
        header: Arc<FrozenRun>,
        node: Node,
        launch: LaunchBinding,
    ) -> PortFuture<'_, ()> {
        Box::pin(async move {
            if header.run != self.header.run
                || header.proposal != self.header.proposal
                || header.workflow != self.header.workflow
                || header.project != self.header.project
                || header.environment != self.header.environment
                || header.fingerprint != self.header.fingerprint
                || header.graph().node(node.id()) != Some(&node)
            {
                return Err("preparation context differs from selected frozen run/node".into());
            }
            let environment = self.environments.resolve(&launch).await?;
            if let Node::Command { argv, .. } = &node {
                let program = argv.first().ok_or("command argv is empty")?.clone();
                super::command::resolve_executable(
                    launch.clone(),
                    program,
                    environment.into_environment().into_values(),
                )
                .await?;
            }
            self.resources.verify().await?;
            if let Node::Agent { agent, .. } = &node {
                self.resources
                    .selection(&header.factory.agents[agent].skills)?;
            }
            self.identities.verify(launch).await
        })
    }
}
