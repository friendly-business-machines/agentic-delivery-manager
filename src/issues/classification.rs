//! Closed provider response classification. HTTP success only authorizes native
//! decoding; it is never itself an issue result or fabricated empty collection.
use super::{http::*, *};
use crate::runner::issue_execution::IssueCallOutcome;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestRole {
    Read,
    Mutation,
}
#[derive(Debug, Clone, Copy)]
pub struct ResponseContext {
    pub operation: Operation,
    pub role: RequestRole,
    pub prior_mutation: bool,
}
pub enum HttpDecision {
    Decode,
    Finished(IssueCallOutcome),
}
pub fn failure(
    operation: Operation,
    kind: ErrorKind,
    code: Option<String>,
    message: String,
    external_started: bool,
    redactor: &CredentialRedactor<'_>,
) -> IssueCallOutcome {
    let error = IssueError {
        kind,
        code,
        message,
    };
    let result = IssueResult {
        schema_version: ISSUE_CONTRACT_VERSION,
        operation,
        outcome: error.outcome(),
        error: Some(error),
        data: ResultData::None,
    };
    match redactor.result(&result) {
        Ok(safe) => IssueCallOutcome::Sanitized {
            result: Box::new(safe.bound_diagnostic()),
            external_started,
        },
        Err(_) => uncertain("provider failure could not be represented safely", redactor),
    }
}
pub fn uncertain(message: &str, redactor: &CredentialRedactor<'_>) -> IssueCallOutcome {
    let message = redactor.text(message);
    let mut end = message.len().min(64 * 1024);
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    IssueCallOutcome::Uncertain {
        reason: if end == 0 {
            "provider effect is unresolved".into()
        } else {
            message[..end].into()
        },
    }
}
pub fn invalid_response(
    context: ResponseContext,
    redactor: &CredentialRedactor<'_>,
) -> IssueCallOutcome {
    if context.role == RequestRole::Mutation || context.prior_mutation {
        uncertain(
            "provider response is incomplete, malformed, or has unresolved mutation effects",
            redactor,
        )
    } else {
        failure(
            context.operation,
            ErrorKind::Protocol,
            None,
            "provider response did not satisfy the native result contract".into(),
            true,
            redactor,
        )
    }
}
pub fn transport_failure(
    context: ResponseContext,
    error: HttpError,
    redactor: &CredentialRedactor<'_>,
) -> IssueCallOutcome {
    if error.send == HttpSendState::MayHaveStarted || context.prior_mutation {
        return uncertain(
            "HTTP call may have started but has no attributable complete result",
            redactor,
        );
    }
    let kind = match error.kind {
        HttpErrorKind::Authentication => ErrorKind::Authentication,
        HttpErrorKind::RequestLimit
        | HttpErrorKind::ResponseLimit
        | HttpErrorKind::HeaderLimit
        | HttpErrorKind::Deadline
        | HttpErrorKind::ConnectDeadline => ErrorKind::Limit,
        HttpErrorKind::Configuration | HttpErrorKind::Destination => ErrorKind::InvalidInput,
        _ => ErrorKind::Transport,
    };
    failure(
        context.operation,
        kind,
        None,
        error.to_string(),
        false,
        redactor,
    )
}
pub fn classify_http(
    context: ResponseContext,
    response: &HttpResponse,
    redactor: &CredentialRedactor<'_>,
) -> HttpDecision {
    let status = response.status();
    if (200..300).contains(&status) {
        return HttpDecision::Decode;
    }
    if context.prior_mutation {
        return HttpDecision::Finished(uncertain(
            "a mutation preceded an unsuccessful provider follow-up; effect remains unresolved",
            redactor,
        ));
    }
    let kind = match status {
        401 => ErrorKind::Authentication,
        403 if response.header("retry-after").is_some() => ErrorKind::Throttled,
        403 => ErrorKind::Permission,
        404 => ErrorKind::NotFoundOrInaccessible,
        409 => ErrorKind::Conflict,
        429 => ErrorKind::Throttled,
        400 | 422 if context.role == RequestRole::Read => ErrorKind::InvalidInput,
        _ if context.role == RequestRole::Read => ErrorKind::Transport,
        _ => {
            return HttpDecision::Finished(uncertain(
                "provider mutation returned an ambiguous unsuccessful response",
                redactor,
            ));
        }
    };
    let base = match kind {
        ErrorKind::NotFoundOrInaccessible => {
            "issue is missing or inaccessible; this is not proof of global absence"
        }
        ErrorKind::Authentication => "provider rejected authentication",
        ErrorKind::Permission => "provider denied permission",
        ErrorKind::Throttled => "provider throttled this request; no automatic retry",
        ErrorKind::Conflict => "provider reported a conflict",
        _ => "provider reported an unsuccessful request",
    };
    let detail = crate::run_store::decode::<serde_json::Value>(response.body())
        .ok()
        .and_then(|v| v.get("message").and_then(|v| v.as_str()).map(str::to_owned));
    let message = detail.map_or_else(|| base.into(), |detail| format!("{base}: {detail}"));
    HttpDecision::Finished(failure(
        context.operation,
        kind,
        Some(format!("HTTP_{status}")),
        message,
        true,
        redactor,
    ))
}
/// Check errors, required data, and (for mutations) the native success flag.
/// Adapters must still decode and validate operation-specific IDs/result fields.
pub fn graphql_data(
    context: ResponseContext,
    response: &HttpResponse,
    mutation_root: Option<&str>,
    redactor: &CredentialRedactor<'_>,
) -> Result<serde_json::Value, IssueCallOutcome> {
    if let HttpDecision::Finished(outcome) = classify_http(context, response, redactor) {
        return Err(outcome);
    }
    let value: serde_json::Value = crate::run_store::decode(response.body())
        .map_err(|_| invalid_response(context, redactor))?;
    let object = value
        .as_object()
        .ok_or_else(|| invalid_response(context, redactor))?;
    if let Some(errors) = object.get("errors") {
        let errors = errors
            .as_array()
            .ok_or_else(|| invalid_response(context, redactor))?;
        if !errors.is_empty() {
            let first = &errors[0];
            let message = first
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("GraphQL operation failed");
            let code = first
                .get("extensions")
                .and_then(|v| v.get("code"))
                .and_then(|v| v.as_str())
                .filter(|s| {
                    s.len() <= 128
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                });
            let kind = match code {
                Some("UNAUTHENTICATED") => ErrorKind::Authentication,
                Some("FORBIDDEN") => ErrorKind::Permission,
                Some("RATE_LIMITED") => ErrorKind::Throttled,
                Some("GRAPHQL_VALIDATION_FAILED" | "GRAPHQL_PARSE_FAILED") => {
                    ErrorKind::InvalidInput
                }
                _ => ErrorKind::Protocol,
            };
            let has_data = object.get("data").is_some_and(|d| !d.is_null());
            if context.prior_mutation
                || context.role == RequestRole::Mutation
                    && (has_data || kind == ErrorKind::Protocol)
            {
                return Err(uncertain(
                    "GraphQL mutation errors or partial data leave effects unresolved",
                    redactor,
                ));
            }
            return Err(failure(
                context.operation,
                kind,
                code.map(str::to_owned),
                message.into(),
                true,
                redactor,
            ));
        }
    }
    let data = object
        .get("data")
        .filter(|v| v.is_object())
        .ok_or_else(|| invalid_response(context, redactor))?;
    if let Some(root) = mutation_root {
        if context.role != RequestRole::Mutation
            || data
                .get(root)
                .and_then(|v| v.get("success"))
                .and_then(|v| v.as_bool())
                != Some(true)
        {
            return Err(invalid_response(context, redactor));
        }
    } else if context.role == RequestRole::Mutation {
        return Err(invalid_response(context, redactor));
    }
    Ok(data.clone())
}
