//! Bounded asynchronous file/credential preparation, separate from provider
//! execution. The coordinator supplies bindings; preparation never selects work.
use super::{
    issue_execution::IssueAuthorization, issue_files::*, issue_records::*,
    issue_results::issue_workspace_path, records::*,
};
use crate::{issues::*, model::Node};
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};
use std::sync::Arc;

pub struct IssuePreparationInput {
    pub header: Arc<FrozenRun>,
    pub visit: Visit,
    /// Recovery uses this immutable request, never the original argument file.
    pub prepared: Option<PreparedIssueRequest>,
    pub binding: Option<IssueBindingRecord>,
}
pub enum IssuePreparation {
    Ready {
        prepared: Box<PreparedIssueRequest>,
        authorization: IssueAuthorization,
    },
    Rejected(Box<SanitizedIssueResult>),
    Waiting,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestEnvelope {
    schema_version: u32,
    arguments: Map<String, Value>,
    #[serde(default, deserialize_with = "present_target")]
    target: Option<IssueRef>,
}
fn present_target<'de, D: Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<IssueRef>, D::Error> {
    IssueRef::deserialize(d).map(Some)
}

pub(crate) async fn prepare(
    input: IssuePreparationInput,
    credentials: Arc<dyn CredentialPort>,
    workspace: Option<Arc<dyn IssueWorkspacePort>>,
    limits: IssuePreparationLimits,
) -> Result<IssuePreparation> {
    limits.validate()?;
    let header = &input.header;
    let Node::Issue {
        tracker,
        operation,
        target,
        request_file,
        ..
    } = header
        .graph()
        .node(&input.visit.node)
        .ok_or("missing issue preparation node")?
    else {
        return Err("issue preparation requires an issue node".into());
    };
    let Some(tracker) = header.issue_connection(tracker) else {
        return Ok(IssuePreparation::Waiting);
    };
    if input.prepared.is_none()
        && let Some(IssueTarget::Context(selector)) = target
        && input
            .binding
            .as_ref()
            .and_then(|b| b.issue(selector.context, tracker))
            .is_none()
    {
        return Ok(IssuePreparation::Waiting);
    }
    let connection = header
        .factory
        .issue_trackers
        .get(tracker)
        .ok_or("missing frozen issue connection")?
        .clone();
    let secret = match tokio::task::spawn_blocking(move || {
        resolve_credentials(&connection, credentials.as_ref())
    })
    .await
    .map_err(|_| "issue credential worker failed")?
    {
        Ok(secret) => secret,
        Err(error) => {
            return rejection(
                *operation,
                ErrorKind::Authentication,
                error.to_string(),
                &CredentialRedactor::new([]),
            );
        }
    };
    // A prepared visit bypasses the port entirely, including path expansion. Its
    // argument file may have changed, vanished, or become a symlink after capture.
    let file = if input.prepared.is_none()
        && let Some(pattern) = request_file
    {
        let path = issue_workspace_path(pattern, header, &input.visit, false)
            .map_err(|_| "unsafe declared request path")?;
        Some(if let Some(workspace) = workspace {
            match tokio::time::timeout(limits.deadline, workspace.read(path, limits.request_bytes))
                .await
            {
                Ok(Ok(bytes)) if bytes.len() <= limits.request_bytes => Ok(bytes),
                Ok(Ok(_)) => Err(IssueFileError::Limit),
                Ok(Err(error)) => Err(error),
                Err(_) => Err(IssueFileError::Deadline),
            }
        } else {
            Err(IssueFileError::NotConfigured)
        })
    } else {
        None
    };
    tokio::task::spawn_blocking(move || finish(input, secret, file))
        .await
        .map_err(|_| "issue input worker failed")?
}
fn finish(
    input: IssuePreparationInput,
    secret: Option<Secret>,
    file: Option<std::result::Result<Vec<u8>, IssueFileError>>,
) -> Result<IssuePreparation> {
    let header = &input.header;
    let Node::Issue {
        tracker,
        operation,
        target,
        arguments,
        ..
    } = header
        .graph()
        .node(&input.visit.node)
        .ok_or("missing issue node")?
    else {
        return Err("not an issue node".into());
    };
    let Some(tracker) = header.issue_connection(tracker) else {
        return Ok(IssuePreparation::Waiting);
    };
    let connection = header
        .factory
        .issue_trackers
        .get(tracker)
        .ok_or("missing frozen connection")?;
    let redactor = CredentialRedactor::new(secret.iter());
    let prepared = if let Some(prepared) = input.prepared {
        prepared.validate(header, &input.visit)?;
        prepared
    } else {
        let (arguments, file_target) = if let Some(file) = file {
            let bytes = match file {
                Ok(bytes) => bytes,
                Err(error) => {
                    return rejection(
                        *operation,
                        if matches!(error, IssueFileError::Limit | IssueFileError::Deadline) {
                            ErrorKind::Limit
                        } else {
                            ErrorKind::InvalidInput
                        },
                        error.to_string(),
                        &redactor,
                    );
                }
            };
            let envelope: RequestEnvelope = match crate::run_store::decode(&bytes) {
                Ok(value) => value,
                Err(_) => {
                    return rejection(
                        *operation,
                        ErrorKind::InvalidInput,
                        "invalid request-file JSON envelope or duplicate key".into(),
                        &redactor,
                    );
                }
            };
            if envelope.schema_version != 1 {
                return rejection(
                    *operation,
                    ErrorKind::UnsupportedVersion,
                    "unsupported request-file schema version".into(),
                    &redactor,
                );
            }
            if target.is_some() && envelope.target.is_some() {
                return rejection(
                    *operation,
                    ErrorKind::InvalidInput,
                    "request file conflicts with the declared target".into(),
                    &redactor,
                );
            }
            (envelope.arguments, envelope.target)
        } else {
            (arguments.clone().unwrap_or_default(), None)
        };
        let target = match target {
            Some(IssueTarget::Literal(reference)) => Some(reference.clone()),
            Some(IssueTarget::Starting(_)) => header.starting_issue().cloned(),
            Some(IssueTarget::Context(selector)) => match input
                .binding
                .as_ref()
                .and_then(|b| b.issue(selector.context, tracker))
            {
                Some(reference) => Some(reference.clone()),
                None => return Ok(IssuePreparation::Waiting),
            },
            None => file_target,
        };
        let args = match IssueArguments::decode(*operation, arguments) {
            Ok(args) => args,
            Err(_) => {
                return rejection(
                    *operation,
                    ErrorKind::InvalidInput,
                    "invalid issue arguments".into(),
                    &redactor,
                );
            }
        };
        let action = match args.bind(target) {
            Ok(action) => action,
            Err(_) => {
                return rejection(
                    *operation,
                    ErrorKind::InvalidInput,
                    "invalid issue target".into(),
                    &redactor,
                );
            }
        };
        let request = IssueRequest {
            schema_version: ISSUE_CONTRACT_VERSION,
            connection: tracker.to_owned(),
            action,
        };
        if serde_json::to_vec(&request)
            .map_err(|_| "cannot measure issue request")?
            .len()
            > MAX_ISSUE_REQUEST_BYTES
        {
            return rejection(
                *operation,
                ErrorKind::Limit,
                "concrete issue request exceeds its byte bound".into(),
                &redactor,
            );
        }
        if redactor.check_request(&request).is_err() {
            return rejection(
                *operation,
                ErrorKind::InvalidInput,
                "issue request contains a resolved credential".into(),
                &redactor,
            );
        }
        match PreparedIssueRequest::new(header, &input.visit, request, input.binding) {
            Ok(prepared) => prepared,
            Err(_) => {
                return rejection(
                    *operation,
                    ErrorKind::InvalidInput,
                    "issue request does not match its frozen declaration".into(),
                    &redactor,
                );
            }
        }
    };
    match IssueAuthorization::from_secret(&prepared.request, connection, secret) {
        Ok(authorization) => Ok(IssuePreparation::Ready {
            prepared: Box::new(prepared),
            authorization,
        }),
        Err(_) => rejection(
            *operation,
            ErrorKind::InvalidInput,
            "issue request failed authorization or request bounds".into(),
            &CredentialRedactor::new([]),
        ),
    }
}
fn rejection(
    operation: Operation,
    kind: ErrorKind,
    message: String,
    redactor: &CredentialRedactor<'_>,
) -> Result<IssuePreparation> {
    let error = IssueError {
        kind,
        code: Some("preparation".into()),
        message,
    };
    let result = IssueResult {
        schema_version: ISSUE_CONTRACT_VERSION,
        operation,
        outcome: error.outcome(),
        data: ResultData::None,
        error: Some(error),
    };
    Ok(IssuePreparation::Rejected(Box::new(
        redactor.result(&result)?,
    )))
}
