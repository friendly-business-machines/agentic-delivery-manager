//! Read-only discovery admission below workflow-visit execution.
use super::*;
pub const UNSETTLED_DISCOVERY: &str = "discovery native scope could not be confirmed stopped";

#[derive(Debug, Clone)]
pub struct DiscoveryRead {
    pub epoch: String,
    pub read: String,
    pub connection: String,
    pub query: IssueQuery,
}
impl DiscoveryRead {
    fn request(&self) -> Result<IssueRequest, String> {
        for id in [&self.epoch, &self.read] {
            if id.is_empty() || id.len() > 256 || id.contains('\0') {
                return Err("invalid discovery identity".into());
            }
        }
        let request = IssueRequest {
            schema_version: ISSUE_CONTRACT_VERSION,
            connection: self.connection.clone(),
            action: IssueAction::List {
                query: self.query.clone(),
            },
        };
        request.validate()?;
        if serde_json::to_vec(&request)
            .map_err(|_| "cannot measure discovery request")?
            .len()
            > 1024 * 1024
        {
            return Err("discovery request exceeds size limit".into());
        }
        Ok(request)
    }
}
impl TrackerIntegrations {
    pub async fn read(
        &self,
        read: &DiscoveryRead,
        connection: &TrackerConnection,
        credential: Option<&Secret>,
    ) -> Result<SanitizedIssueResult, String> {
        let request = read.request()?;
        connection.validate()?;
        let binding = self
            .bindings
            .get(&read.connection)
            .ok_or("no configured discovery integration")?;
        if binding.connection != *connection {
            return Err("discovery connection differs from configured integration".into());
        }
        let redactor = CredentialRedactor::new(credential);
        redactor.check_request(&request)?;
        if !matches!(
            connection,
            TrackerConnection::BacklogMd { .. } | TrackerConnection::Beads { .. }
        ) && credential.is_none()
        {
            return Err("discovery credential unavailable".into());
        }
        let deadline = tokio::time::Instant::now()
            .checked_add(self.limits.operation_deadline)
            .ok_or("invalid discovery deadline")?;
        let _permit = tokio::time::timeout_at(deadline, binding.capacity.clone().acquire_owned())
            .await
            .map_err(|_| "discovery capacity deadline")?
            .map_err(|_| "discovery capacity closed")?;
        let provider_request = ProviderRequest {
            request,
            connection_fingerprint: issue_digest(connection)?,
            identity: NativeCallId::Discovery {
                epoch: read.epoch.clone(),
                read: read.read.clone(),
                sequence: 0,
            },
        };
        let budget = OperationBudget::new(
            Operation::List,
            self.limits.requests_per_operation,
            deadline,
        )?;
        let result = tokio::time::timeout_at(
            deadline,
            binding.adapter.call(TrackerContext {
                prepared: &provider_request,
                connection,
                credential,
                budget: &budget,
            }),
        )
        .await;
        let safe = match result {
            Ok(Ok(IssueCallOutcome::Confirmed { result, .. })) => redactor.result(&result)?,
            Ok(Ok(IssueCallOutcome::Sanitized { result, .. })) => redactor.resanitize(*result)?,
            _ => {
                if !matches!(
                    tokio::time::timeout(
                        self.limits.cancellation_grace,
                        binding
                            .adapter
                            .cancel_read(read.epoch.clone(), read.read.clone()),
                    )
                    .await,
                    Ok(Ok(()))
                ) {
                    return Err(UNSETTLED_DISCOVERY.into());
                }
                return Err(
                    "discovery read incomplete or uncertain; no nonmatch was inferred".into(),
                );
            }
        };
        safe.result().validate()?;
        if safe.result().operation != Operation::List {
            return Err("discovery returned another operation".into());
        }
        if let ResultData::Issues(page) = &safe.result().data {
            let scope = connection.scope()?;
            for item in &page.items {
                item.reference.validate_connection(&read.connection)?;
                if item.reference.scope != scope || item.reference.provider != connection.provider()
                {
                    return Err("discovery result belongs to another scope".into());
                }
            }
        }
        Ok(safe)
    }

    pub async fn cancel_read(&self, read: &DiscoveryRead) -> Result<(), String> {
        let binding = self
            .bindings
            .get(&read.connection)
            .ok_or("no configured discovery integration")?;
        tokio::time::timeout(
            self.limits.cancellation_grace,
            binding
                .adapter
                .cancel_read(read.epoch.clone(), read.read.clone()),
        )
        .await
        .map_err(|_| "discovery cancellation unresolved")?
    }
}
