//! Closed helpers for first-class REST adapters; no automatic pagination or retry.
use super::{classification::*, http::*, integrations::TrackerContext, *};
use crate::runner::{issue_execution::IssueCallOutcome, issue_records::issue_digest};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
pub(crate) type NativeResult<T> = Result<T, IssueCallOutcome>;
pub(crate) fn invalid(ctx: &TrackerContext<'_>) -> IssueCallOutcome {
    invalid_response(
        ResponseContext {
            operation: ctx.prepared.request.action.operation(),
            role: RequestRole::Read,
            prior_mutation: ctx.budget.prior_mutation(),
        },
        &ctx.redactor(),
    )
}
pub(crate) fn reject(ctx: &TrackerContext<'_>, kind: ErrorKind, message: &str) -> IssueCallOutcome {
    if ctx.budget.prior_mutation() {
        uncertain(message, &ctx.redactor())
    } else {
        failure(
            ctx.prepared.request.action.operation(),
            kind,
            None,
            message.into(),
            false,
            &ctx.redactor(),
        )
    }
}
pub(crate) fn success(ctx: &TrackerContext<'_>, data: ResultData) -> IssueCallOutcome {
    let empty = match &data {
        ResultData::Issues(p) => p.items.is_empty(),
        ResultData::Comments(p) => p.items.is_empty(),
        ResultData::Relationships(p) => p.items.is_empty(),
        _ => false,
    };
    IssueCallOutcome::Confirmed {
        result: Box::new(IssueResult {
            schema_version: 1,
            operation: ctx.prepared.request.action.operation(),
            outcome: if empty {
                Outcome::Empty
            } else {
                Outcome::Succeeded
            },
            data,
            error: None,
        }),
        external_started: ctx.budget.requests() > 0,
    }
}
pub(crate) struct JsonReply {
    pub response: HttpResponse,
    pub data: serde_json::Value,
}
pub(crate) async fn exchange(
    ctx: &TrackerContext<'_>,
    client: &HttpClient,
    request: HttpRequest,
    role: RequestRole,
) -> NativeResult<JsonReply> {
    let reply = ctx
        .http(client, request, role)
        .await
        .map_err(|e| e.outcome(&ctx.redactor()))?;
    if let HttpDecision::Finished(outcome) =
        classify_http(reply.context, &reply.response, &ctx.redactor())
    {
        return Err(outcome);
    }
    if role == RequestRole::Read && reply.response.status() != 200 {
        return Err(invalid(ctx));
    }
    let data = if reply.response.status() == 204 {
        serde_json::Value::Null
    } else {
        crate::run_store::decode(reply.response.body()).map_err(|_| invalid(ctx))?
    };
    Ok(JsonReply {
        response: reply.response,
        data,
    })
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cursor {
    version: u32,
    page: u32,
}
pub(crate) fn fingerprint(
    ctx: &TrackerContext<'_>,
    category: Option<MetadataKind>,
) -> NativeResult<String> {
    let mut action = ctx.prepared.request.action.clone();
    match &mut action {
        IssueAction::List { query } => query.page.continuation = None,
        IssueAction::CommentsList { page, .. } | IssueAction::RelationsList { page, .. } => {
            page.continuation = None
        }
        IssueAction::Metadata { categories, page } => {
            page.continuation = None;
            if let Some(category) = category {
                *categories = vec![category];
            }
        }
        _ => {}
    }
    issue_digest(&(&ctx.prepared.connection_fingerprint, action)).map_err(|_| invalid(ctx))
}
pub(crate) fn page_number(
    ctx: &TrackerContext<'_>,
    request: &PageRequest,
    category: Option<MetadataKind>,
) -> NativeResult<u32> {
    if let Some(cursor) = &request.continuation {
        if cursor.query_fingerprint != fingerprint(ctx, category)? {
            return Err(reject(
                ctx,
                ErrorKind::InvalidInput,
                "REST cursor belongs to a different frozen native query",
            ));
        }
        let cursor: Cursor = crate::run_store::decode(cursor.opaque.as_bytes())
            .map_err(|_| reject(ctx, ErrorKind::InvalidInput, "invalid REST page cursor"))?;
        if cursor.version != 1 || cursor.page == 0 {
            return Err(reject(
                ctx,
                ErrorKind::InvalidInput,
                "unsupported REST page cursor",
            ));
        }
        Ok(cursor.page)
    } else {
        Ok(1)
    }
}
pub(crate) fn continuation(
    ctx: &TrackerContext<'_>,
    number: u32,
    category: Option<MetadataKind>,
) -> NativeResult<Continuation> {
    Ok(Continuation {
        opaque: serde_json::to_string(&Cursor {
            version: 1,
            page: number,
        })
        .unwrap(),
        query_fingerprint: fingerprint(ctx, category)?,
    })
}
pub(crate) fn window<T>(
    ctx: &TrackerContext<'_>,
    items: Vec<T>,
    request: &PageRequest,
    category: MetadataKind,
) -> NativeResult<Page<T>> {
    local_window(ctx, items, request, Some(category))
}
pub(crate) fn local_window<T>(
    ctx: &TrackerContext<'_>,
    items: Vec<T>,
    request: &PageRequest,
    category: Option<MetadataKind>,
) -> NativeResult<Page<T>> {
    let number = page_number(ctx, request, category)?;
    let offset = (u64::from(number) - 1) * u64::from(request.size);
    let end = offset + u64::from(request.size);
    let next = if end < (items.len() as u64) {
        Some(continuation(
            ctx,
            number.checked_add(1).ok_or_else(|| invalid(ctx))?,
            category,
        )?)
    } else {
        None
    };
    Ok(Page {
        items: items
            .into_iter()
            .skip(usize::try_from(offset).unwrap_or(usize::MAX))
            .take(request.size as usize)
            .collect(),
        completeness: if next.is_some() {
            Completeness::More
        } else {
            Completeness::Complete
        },
        continuation: next,
    })
}
// GitHub's documented Link profile. Delimiters inside angle URIs or quoted
// attributes do not split a link; malformed/duplicate rel=next is never exhaustion.
fn link_parts(value: &str) -> Result<Vec<&str>, ()> {
    let mut out = Vec::new();
    let (mut angle, mut quote, mut start) = (false, false, 0);
    for (i, c) in value.char_indices() {
        match c {
            '<' if !quote => {
                if angle {
                    return Err(());
                }
                angle = true;
            }
            '>' if !quote => {
                if !angle {
                    return Err(());
                }
                angle = false;
            }
            '"' if !angle => quote = !quote,
            ',' if !angle && !quote => {
                out.push(value[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    if angle || quote {
        return Err(());
    }
    out.push(value[start..].trim());
    Ok(out)
}
fn query_map(url: &url::Url) -> Result<BTreeMap<String, String>, ()> {
    let mut map = BTreeMap::new();
    for (k, v) in url.query_pairs() {
        if map.insert(k.into_owned(), v.into_owned()).is_some() {
            return Err(());
        }
    }
    Ok(map)
}
pub(crate) fn link_page(
    ctx: &TrackerContext<'_>,
    scope: &HttpScope,
    current: &HttpTarget,
    response: &HttpResponse,
    category: Option<MetadataKind>,
) -> NativeResult<Option<Continuation>> {
    let mut next = None;
    for (_, header) in response
        .headers()
        .filter(|(name, _)| name.eq_ignore_ascii_case("link"))
    {
        for part in link_parts(header).map_err(|_| invalid(ctx))? {
            let (href, params) = part
                .strip_prefix('<')
                .and_then(|p| p.split_once('>'))
                .ok_or_else(|| invalid(ctx))?;
            let mut rel = None;
            for param in params.split(';').filter(|p| !p.trim().is_empty()) {
                let (k, v) = param.trim().split_once('=').ok_or_else(|| invalid(ctx))?;
                if k == "rel" {
                    if rel.is_some() {
                        return Err(invalid(ctx));
                    }
                    rel = Some(v.trim().trim_matches('"'));
                }
            }
            let rel = rel.ok_or_else(|| invalid(ctx))?;
            if rel
                .split_ascii_whitespace()
                .any(|r| r.eq_ignore_ascii_case("next"))
            {
                if next.is_some() {
                    return Err(invalid(ctx));
                }
                let target = scope.pagination_link(current, href).map_err(|_| {
                    reject(
                        ctx,
                        ErrorKind::Protocol,
                        "native next-page link leaves the frozen API destination",
                    )
                })?;
                let expected = url::Url::parse(current.as_str()).map_err(|_| invalid(ctx))?;
                let actual = url::Url::parse(target.as_str()).map_err(|_| invalid(ctx))?;
                if expected.path() != actual.path() {
                    return Err(reject(
                        ctx,
                        ErrorKind::Protocol,
                        "native next-page link changes the selected endpoint",
                    ));
                }
                let mut expected = query_map(&expected).map_err(|_| invalid(ctx))?;
                let mut actual = query_map(&actual).map_err(|_| invalid(ctx))?;
                let current = expected
                    .remove("page")
                    .and_then(|p| p.parse::<u32>().ok())
                    .unwrap_or(1);
                let number = actual
                    .remove("page")
                    .and_then(|p| p.parse::<u32>().ok())
                    .ok_or_else(|| invalid(ctx))?;
                if expected != actual || current.checked_add(1) != Some(number) {
                    return Err(reject(
                        ctx,
                        ErrorKind::Protocol,
                        "native next-page link changes filters or skips its native page",
                    ));
                }
                next = Some(continuation(ctx, number, category)?);
            }
        }
    }
    Ok(next)
}
