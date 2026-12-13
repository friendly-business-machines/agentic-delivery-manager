use super::*;
pub(super) struct ReqwestBackend {
    client: reqwest::Client,
}
impl ReqwestBackend {
    pub fn new(limits: &HttpLimits, roots: &[Vec<u8>]) -> HttpResult<Self> {
        // Disable protocol-level retries AND pooled-connection replay opportunities.
        // HTTP/1.1 only; each exchange uses a new, non-pooled TLS connection. Redirects,
        // cookies, compression, system proxies, and native/environment roots are absent.
        let mut builder = reqwest::Client::builder()
            .use_rustls_tls()
            .tls_built_in_root_certs(false)
            .tls_built_in_webpki_certs(true)
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .no_zstd()
            .https_only(true)
            .http1_only()
            .pool_max_idle_per_host(0)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .referer(false)
            .no_proxy()
            .danger_accept_invalid_certs(false)
            .danger_accept_invalid_hostnames(false)
            .connect_timeout(limits.connect_timeout)
            .timeout(limits.call_timeout)
            .user_agent("adm-issue/0.1");
        for root in roots {
            builder = builder.add_root_certificate(
                reqwest::Certificate::from_der(root)
                    .map_err(|_| HttpError::not_sent(HttpErrorKind::Configuration))?,
            );
        }
        let client = builder
            .build()
            .map_err(|_| HttpError::not_sent(HttpErrorKind::Configuration))?;
        Ok(Self { client })
    }
}
impl HttpBackend for ReqwestBackend {
    fn exchange<'a>(&'a self, attempt: HttpAttempt<'a>) -> HttpFuture<'a, HttpIncoming> {
        Box::pin(async move {
            let (name, value) = attempt.authorization_header()?;
            let mut request = self
                .client
                .request(
                    attempt.request.method.reqwest(),
                    attempt.request.target.url().clone(),
                )
                .header(name, value)
                .header("accept", "application/json")
                .header("connection", "close");
            if !attempt.request.body.is_empty() {
                request = request
                    .header("content-type", "application/json")
                    .body(attempt.request.body.clone());
            }
            if let Some(version) = &attempt.request.github_version {
                request = request
                    .header("x-github-api-version", version)
                    .header("accept", "application/vnd.github+json");
            }
            let response = request.send().await.map_err(classify)?;
            let status = response.status().as_u16();
            let mut headers = Vec::new();
            for (name, value) in response.headers() {
                headers.push((
                    name.as_str().to_owned(),
                    value
                        .to_str()
                        .map_err(|_| HttpError::possible(HttpErrorKind::Protocol))?
                        .to_owned(),
                ));
            }
            Ok(HttpIncoming {
                status,
                headers,
                body: Box::new(ReqwestBody(response)),
            })
        })
    }
}
struct ReqwestBody(reqwest::Response);
impl HttpBody for ReqwestBody {
    fn next_chunk(&mut self) -> HttpFuture<'_, Option<Vec<u8>>> {
        Box::pin(async move {
            self.0
                .chunk()
                .await
                .map(|v| v.map(|b| b.to_vec()))
                .map_err(|error| {
                    HttpError::possible(if error.is_timeout() {
                        HttpErrorKind::Deadline
                    } else {
                        HttpErrorKind::Transport
                    })
                })
        })
    }
}
fn classify(error: reqwest::Error) -> HttpError {
    // Never keep the source chain or Display: it may contain URLs/credentials.
    if error.is_connect() {
        HttpError::not_sent(if error.is_timeout() {
            HttpErrorKind::ConnectDeadline
        } else {
            HttpErrorKind::Connect
        })
    } else {
        HttpError::possible(if error.is_timeout() {
            HttpErrorKind::Deadline
        } else {
            HttpErrorKind::Transport
        })
    }
}
