//! Explicit one-attempt HTTP boundary for native provider adapters. No client is
//! constructed by definition loading. Raw responses are transient, not receipts.
pub mod fake;
mod live;
mod scope;
use super::Secret;
use reqwest::header::HeaderValue;
pub use scope::{HttpAuthentication, HttpCredentials, HttpScope, HttpTarget};
use std::{fmt, future::Future, pin::Pin, sync::Arc, time::Duration};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpSendState {
    NotSent,
    MayHaveStarted,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpErrorKind {
    Configuration,
    Destination,
    Authentication,
    RequestLimit,
    ResponseLimit,
    HeaderLimit,
    Deadline,
    Connect,
    ConnectDeadline,
    Protocol,
    Redirect,
    Unscripted,
    Transport,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HttpError {
    pub kind: HttpErrorKind,
    pub send: HttpSendState,
    pub status: Option<u16>,
}
impl HttpError {
    pub fn not_sent(kind: HttpErrorKind) -> Self {
        Self {
            kind,
            send: HttpSendState::NotSent,
            status: None,
        }
    }
    pub fn possible(kind: HttpErrorKind) -> Self {
        Self {
            kind,
            send: HttpSendState::MayHaveStarted,
            status: None,
        }
    }
}
impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "HTTP {:?} ({:?})", self.kind, self.send)
    }
}
impl std::error::Error for HttpError {}
pub type HttpResult<T> = Result<T, HttpError>;
pub type HttpFuture<'a, T> = Pin<Box<dyn Future<Output = HttpResult<T>> + Send + 'a>>;
#[derive(Debug, Clone)]
pub struct HttpLimits {
    pub call_timeout: Duration,
    pub connect_timeout: Duration,
    pub request_bytes: usize,
    pub response_bytes: usize,
    pub header_bytes: usize,
    pub target_bytes: usize,
    pub max_headers: usize,
}
impl Default for HttpLimits {
    fn default() -> Self {
        Self {
            call_timeout: Duration::from_secs(30),
            connect_timeout: Duration::from_secs(5),
            request_bytes: 1024 * 1024,
            response_bytes: 8 * 1024 * 1024,
            header_bytes: 64 * 1024,
            target_bytes: 8192,
            max_headers: 128,
        }
    }
}
impl HttpLimits {
    pub fn validate(&self) -> HttpResult<()> {
        if self.call_timeout.is_zero()
            || self.connect_timeout.is_zero()
            || tokio::time::Instant::now()
                .checked_add(self.call_timeout)
                .is_none()
            || tokio::time::Instant::now()
                .checked_add(self.connect_timeout)
                .is_none()
            || [
                self.request_bytes,
                self.response_bytes,
                self.header_bytes,
                self.target_bytes,
                self.max_headers,
            ]
            .contains(&0)
            || [
                self.request_bytes,
                self.response_bytes,
                self.header_bytes,
                self.target_bytes,
            ]
            .iter()
            .any(|n| *n > isize::MAX as usize)
        {
            return Err(HttpError::not_sent(HttpErrorKind::Configuration));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpMethod {
    Get,
    Head,
    Post,
    Patch,
    Put,
    Delete,
}
impl HttpMethod {
    fn reqwest(self) -> reqwest::Method {
        match self {
            Self::Get => reqwest::Method::GET,
            Self::Head => reqwest::Method::HEAD,
            Self::Post => reqwest::Method::POST,
            Self::Patch => reqwest::Method::PATCH,
            Self::Put => reqwest::Method::PUT,
            Self::Delete => reqwest::Method::DELETE,
        }
    }
}
/// No Serialize/Debug dump of URL, body, or credential-bearing headers.
#[derive(Clone)]
pub struct HttpRequest {
    method: HttpMethod,
    target: HttpTarget,
    body: Vec<u8>,
    github_version: Option<String>,
}
impl HttpRequest {
    pub fn new(method: HttpMethod, target: HttpTarget) -> Self {
        Self {
            method,
            target,
            body: vec![],
            github_version: None,
        }
    }
    pub fn json(mut self, value: &impl serde::Serialize) -> HttpResult<Self> {
        self.body =
            serde_json::to_vec(value).map_err(|_| HttpError::not_sent(HttpErrorKind::Protocol))?;
        Ok(self)
    }
    pub fn github_version(mut self, value: &str) -> HttpResult<Self> {
        if value.len() != 10
            || !value.bytes().enumerate().all(|(i, b)| {
                if i == 4 || i == 7 {
                    b == b'-'
                } else {
                    b.is_ascii_digit()
                }
            })
        {
            return Err(HttpError::not_sent(HttpErrorKind::Protocol));
        }
        self.github_version = Some(value.into());
        Ok(self)
    }
    pub fn method(&self) -> HttpMethod {
        self.method
    }
    pub fn target(&self) -> &HttpTarget {
        &self.target
    }
    pub fn body(&self) -> &[u8] {
        &self.body
    }
    pub fn api_version(&self) -> Option<&str> {
        self.github_version.as_deref()
    }
}
impl fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpRequest")
            .field("method", &self.method)
            .field("scope", &self.target.fingerprint())
            .finish_non_exhaustive()
    }
}
/// Backend implementors are trusted to perform only one exchange, to verify TLS,
/// and to return a streaming body. The production backend is fixed-policy reqwest.
pub trait HttpBackend: Send + Sync {
    fn exchange<'a>(&'a self, attempt: HttpAttempt<'a>) -> HttpFuture<'a, HttpIncoming>;
}
pub struct HttpAttempt<'a> {
    pub request: &'a HttpRequest,
    pub limits: &'a HttpLimits,
    credentials: &'a HttpCredentials<'a>,
}
impl HttpAttempt<'_> {
    pub fn authentication(&self) -> HttpAuthentication {
        self.credentials.kind()
    }
    /// Explicit authenticated transport access. HeaderValue's Debug is sensitive.
    pub fn authorization_header(&self) -> HttpResult<(&'static str, HeaderValue)> {
        self.credentials.header()
    }
}
pub trait HttpBody: Send {
    fn next_chunk(&mut self) -> HttpFuture<'_, Option<Vec<u8>>>;
}
pub struct HttpIncoming {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Box<dyn HttpBody>,
}
/// Transient raw data. Adapters must classify/sanitize typed fields before any
/// persistence; intentionally no Debug, Serialize, or transparent error source.
pub struct HttpResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}
impl HttpResponse {
    pub fn status(&self) -> u16 {
        self.status
    }
    pub fn body(&self) -> &[u8] {
        &self.body
    }
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
    pub fn headers(&self) -> impl Iterator<Item = (&str, &str)> {
        self.headers.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }
}
/// No Default or live fallback. Bind a client, its credential capability, and
/// every target to the same frozen named connection fingerprint.
pub struct HttpClient {
    scope: HttpScope,
    limits: HttpLimits,
    backend: Arc<dyn HttpBackend>,
}
impl HttpClient {
    pub fn with_backend(
        scope: HttpScope,
        limits: HttpLimits,
        backend: Arc<dyn HttpBackend>,
    ) -> HttpResult<Self> {
        limits.validate()?;
        Ok(Self {
            scope,
            limits,
            backend,
        })
    }
    pub fn live(scope: HttpScope, limits: HttpLimits) -> HttpResult<Self> {
        Self::live_with_additional_roots(scope, limits, &[])
    }
    /// Explicit host-owned additional CA roots; certificate/hostname verification
    /// stays enabled. No workflow setting or insecure TLS opt-out exists.
    pub fn live_with_additional_roots(
        scope: HttpScope,
        limits: HttpLimits,
        roots: &[Vec<u8>],
    ) -> HttpResult<Self> {
        limits.validate()?;
        let backend = Arc::new(live::ReqwestBackend::new(&limits, roots)?);
        Self::with_backend(scope, limits, backend)
    }
    pub fn scope(&self) -> &HttpScope {
        &self.scope
    }
    pub fn limits(&self) -> &HttpLimits {
        &self.limits
    }
    pub async fn execute(
        &self,
        request: HttpRequest,
        credentials: &HttpCredentials<'_>,
    ) -> HttpResult<HttpResponse> {
        self.scope.check(&request.target)?;
        if credentials.fingerprint() != self.scope.fingerprint() {
            return Err(HttpError::not_sent(HttpErrorKind::Authentication));
        }
        if request.target.as_str().len() > self.limits.target_bytes
            || request.body.len() > self.limits.request_bytes
        {
            return Err(HttpError::not_sent(HttpErrorKind::RequestLimit));
        }
        if credentials.secret().expose().len().saturating_add(256) > self.limits.header_bytes {
            return Err(HttpError::not_sent(HttpErrorKind::HeaderLimit));
        }
        credentials.header()?;
        if contains_secret(&request, credentials.secret()) {
            return Err(HttpError::not_sent(HttpErrorKind::Authentication));
        }
        let operation = async {
            let mut incoming = self
                .backend
                .exchange(HttpAttempt {
                    request: &request,
                    limits: &self.limits,
                    credentials,
                })
                .await?;
            if !(200..=599).contains(&incoming.status) {
                return Err(HttpError::possible(HttpErrorKind::Protocol));
            }
            let header_bytes = incoming.headers.iter().try_fold(0usize, |n, (k, v)| {
                n.checked_add(k.len())?.checked_add(v.len())?.checked_add(4)
            });
            if incoming.headers.len() > self.limits.max_headers
                || header_bytes.is_none_or(|n| n > self.limits.header_bytes)
            {
                return Err(HttpError::possible(HttpErrorKind::HeaderLimit));
            }
            if (300..400).contains(&incoming.status) {
                return Err(HttpError {
                    kind: HttpErrorKind::Redirect,
                    send: HttpSendState::MayHaveStarted,
                    status: Some(incoming.status),
                });
            }
            if incoming.headers.iter().any(|(k, v)| {
                k.eq_ignore_ascii_case("content-length")
                    && v.parse::<u64>()
                        .map_or(true, |n| n > self.limits.response_bytes as u64)
            }) {
                return Err(HttpError::possible(HttpErrorKind::ResponseLimit));
            }
            let mut body = Vec::new();
            let mut empty_chunks = 0usize;
            let mut until_yield = 64usize;
            while let Some(chunk) = incoming.body.next_chunk().await.map_err(|mut error| {
                error.send = HttpSendState::MayHaveStarted;
                error.status = Some(incoming.status);
                error
            })? {
                if chunk.is_empty() {
                    empty_chunks += 1;
                    if empty_chunks > 16 {
                        return Err(HttpError::possible(HttpErrorKind::Protocol));
                    }
                } else {
                    empty_chunks = 0;
                }
                until_yield -= 1;
                if until_yield == 0 {
                    tokio::task::yield_now().await;
                    until_yield = 64;
                }
                if chunk.len() > self.limits.response_bytes.saturating_sub(body.len()) {
                    return Err(HttpError::possible(HttpErrorKind::ResponseLimit));
                }
                body.try_reserve(chunk.len())
                    .map_err(|_| HttpError::possible(HttpErrorKind::ResponseLimit))?;
                body.extend_from_slice(&chunk);
            }
            Ok(HttpResponse {
                status: incoming.status,
                headers: incoming.headers,
                body,
            })
        };
        tokio::time::timeout(self.limits.call_timeout, operation)
            .await
            .map_err(|_| HttpError::possible(HttpErrorKind::Deadline))?
    }
}
fn contains_secret(request: &HttpRequest, secret: &Secret) -> bool {
    let needle = secret.expose();
    if request
        .github_version
        .as_ref()
        .is_some_and(|v| v.contains(needle))
        || request.target.as_str().contains(needle)
        || request
            .target
            .url()
            .query_pairs()
            .any(|(k, v)| k.contains(needle) || v.contains(needle))
        || request
            .body
            .windows(needle.len())
            .any(|w| w == needle.as_bytes())
    {
        return true;
    }
    if scope::decoded_path(request.target.url().path()).is_ok_and(|path| path.contains(needle)) {
        return true;
    }
    fn value_contains(value: &serde_json::Value, needle: &str) -> bool {
        match value {
            serde_json::Value::String(s) => s.contains(needle),
            serde_json::Value::Array(a) => a.iter().any(|v| value_contains(v, needle)),
            serde_json::Value::Object(m) => m
                .iter()
                .any(|(k, v)| k.contains(needle) || value_contains(v, needle)),
            _ => false,
        }
    }
    serde_json::from_slice::<serde_json::Value>(&request.body)
        .is_ok_and(|v| value_contains(&v, needle))
}
