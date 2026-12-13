use agentic_delivery_manager::issues::{
    http::{fake::*, *},
    *,
};
use std::{sync::Arc, time::Duration};
const TOKEN: &str = "fake-http-token-0123456789";
fn connection(base: &str) -> TrackerConnection {
    TrackerConnection::Github {
        api_base: base.into(),
        repository: "owner/repo".into(),
        credential_env: "TOKEN_REFERENCE".into(),
    }
}
fn scope() -> HttpScope {
    HttpScope::from_connection("primary", &connection("https://example.invalid/api/v3")).unwrap()
}
fn request(scope: &HttpScope, method: HttpMethod) -> HttpRequest {
    HttpRequest::new(
        method,
        scope
            .endpoint(&["repos", "owner", "repo", "issues"], &[])
            .unwrap(),
    )
}
fn fake(limits: HttpLimits) -> (HttpClient, Arc<FakeHttpBackend>) {
    let backend = Arc::new(FakeHttpBackend::default());
    (
        HttpClient::with_backend(scope(), limits, backend.clone()).unwrap(),
        backend,
    )
}
#[test]
fn targets_and_authenticated_pagination_stay_within_the_named_frozen_origin_and_base_path() {
    let scope = scope();
    let current = scope
        .endpoint(
            &["projects", "group/project", "issues"],
            &[("page".into(), "1".into())],
        )
        .unwrap();
    assert!(current.as_str().contains("group%2Fproject"));
    assert!(
        scope
            .pagination_link(&current, "?page=2")
            .unwrap()
            .as_str()
            .ends_with("?page=2")
    );
    assert!(
        scope
            .pagination_link(
                &current,
                "https://example.invalid/api/v3/projects/1/issues?page=3"
            )
            .is_ok()
    );
    for link in [
        "https://other.invalid/api/v3/x",
        "http://example.invalid/api/v3/x",
        "https://example.invalid:444/api/v3/x",
        "/api/v30/x",
        "/outside",
        "//example.invalid/api/v3/x",
        "../x",
        "https://user:pass@example.invalid/api/v3/x",
        "https://@example.invalid/api/v3/x",
        "?page=2#fragment",
        "https://example.invalid/api/v3/%2e%2e/outside",
        "https://example.invalid/api/v3/a%2F..%2F..%2Foutside",
        "https://example.invalid/api/v3/%252e%252e/outside",
        "https://example.invalid/api/v3/x\\outside",
        "https://example.invalid/api/v3/x\n",
    ] {
        assert!(
            scope.pagination_link(&current, link).is_err(),
            "accepted unsafe pagination target"
        );
    }
    for segment in ["..", ".", "x/../outside", "%2e%2e", "x\\outside"] {
        assert!(scope.endpoint(&[segment], &[]).is_err());
    }
    let mut insecure = connection("http://example.invalid/api");
    assert!(HttpScope::from_connection("primary", &insecure).is_err());
    insecure = TrackerConnection::Beads {
        root: ".".into(),
        executable: None,
    };
    assert!(HttpScope::from_connection("primary", &insecure).is_err());
}
#[tokio::test]
async fn foreign_targets_credentials_and_secret_bearing_payloads_fail_before_any_exchange() {
    let (client, backend) = fake(HttpLimits::default());
    let secret = Secret::new(TOKEN.into()).unwrap();
    let credentials = client.scope().credentials(&secret);
    let foreign =
        HttpScope::from_connection("other-name", &connection("https://example.invalid/api/v3"))
            .unwrap();
    assert_eq!(
        client
            .execute(request(&foreign, HttpMethod::Get), &credentials)
            .await
            .err()
            .unwrap()
            .send,
        HttpSendState::NotSent
    );
    assert_eq!(
        client
            .execute(
                request(client.scope(), HttpMethod::Get),
                &foreign.credentials(&secret)
            )
            .await
            .err()
            .unwrap()
            .send,
        HttpSendState::NotSent
    );
    let body = request(client.scope(), HttpMethod::Post)
        .json(&serde_json::json!({"body":TOKEN}))
        .unwrap();
    assert_eq!(
        client.execute(body, &credentials).await.err().unwrap().kind,
        HttpErrorKind::Authentication
    );
    let query = client
        .scope()
        .endpoint(&["issues"], &[("search".into(), TOKEN.into())])
        .unwrap();
    assert!(
        client
            .execute(HttpRequest::new(HttpMethod::Get, query), &credentials)
            .await
            .is_err()
    );
    let path = client.scope().endpoint(&[TOKEN], &[]).unwrap();
    assert!(
        client
            .execute(HttpRequest::new(HttpMethod::Get, path), &credentials)
            .await
            .is_err()
    );
    assert!(backend.calls().is_empty());
    assert!(!format!("{credentials:?}").contains(TOKEN));
    assert!(!format!("{:?}", request(client.scope(), HttpMethod::Get)).contains("/repos/"));
}
#[tokio::test]
async fn fake_http_has_no_live_fallback_and_preserves_native_authentication_modes_without_recording_secrets()
 {
    let providers = vec![
        connection("https://example.invalid/api"),
        TrackerConnection::Gitlab {
            api_base: "https://example.invalid/api/v4".into(),
            project: "123".into(),
            credential_env: "REF".into(),
        },
        TrackerConnection::Gitea {
            api_base: "https://example.invalid/api/v1".into(),
            repository: "owner/repo".into(),
            credential_env: "REF".into(),
        },
        TrackerConnection::Linear {
            api_base: "https://example.invalid/graphql".into(),
            team: "12345678-1234-1234-1234-123456789abc".into(),
            authentication: LinearAuthentication::ApiKey,
            credential_env: "REF".into(),
        },
        TrackerConnection::Linear {
            api_base: "https://example.invalid/graphql".into(),
            team: "12345678-1234-1234-1234-123456789abc".into(),
            authentication: LinearAuthentication::Bearer,
            credential_env: "REF".into(),
        },
    ];
    for (connection, expected) in providers.into_iter().zip([
        HttpAuthentication::Bearer,
        HttpAuthentication::PrivateToken,
        HttpAuthentication::Token,
        HttpAuthentication::ApiKey,
        HttpAuthentication::Bearer,
    ]) {
        let scope = HttpScope::from_connection("primary", &connection).unwrap();
        let backend = Arc::new(FakeHttpBackend::default());
        backend.push(Script::json(200, "{}"));
        let client =
            HttpClient::with_backend(scope, HttpLimits::default(), backend.clone()).unwrap();
        let secret = Secret::new(TOKEN.into()).unwrap();
        let auth = client.scope().credentials(&secret);
        let response = client
            .execute(
                HttpRequest::new(HttpMethod::Post, client.scope().endpoint(&[], &[]).unwrap())
                    .json(&serde_json::json!({"query":"fixture"}))
                    .unwrap(),
                &auth,
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(backend.calls()[0].authentication, expected);
        assert!(!format!("{:?}", backend.calls()).contains(TOKEN));
        let error = client
            .execute(
                HttpRequest::new(HttpMethod::Get, client.scope().endpoint(&[], &[]).unwrap()),
                &auth,
            )
            .await
            .err()
            .unwrap();
        assert_eq!(error.kind, HttpErrorKind::Unscripted);
        assert_eq!(backend.calls().len(), 2);
    }
}
struct HeaderProbe;
impl HttpBackend for HeaderProbe {
    fn exchange<'a>(&'a self, attempt: HttpAttempt<'a>) -> HttpFuture<'a, HttpIncoming> {
        Box::pin(async move {
            let (name, value) = attempt.authorization_header()?;
            assert_eq!(name, "authorization");
            assert!(value.is_sensitive());
            assert!(value.to_str().unwrap() == format!("Bearer {TOKEN}"));
            assert!(!format!("{value:?}").contains(TOKEN));
            Err(HttpError::not_sent(HttpErrorKind::Unscripted))
        })
    }
}
#[tokio::test]
async fn authenticated_header_transport_access_is_explicit_and_debug_redacts_the_resolved_value() {
    let client =
        HttpClient::with_backend(scope(), HttpLimits::default(), Arc::new(HeaderProbe)).unwrap();
    let secret = Secret::new(TOKEN.into()).unwrap();
    let error = client
        .execute(
            request(client.scope(), HttpMethod::Get),
            &client.scope().credentials(&secret),
        )
        .await
        .err()
        .unwrap();
    assert_eq!(error.kind, HttpErrorKind::Unscripted);
}
#[tokio::test]
async fn positive_deadlines_and_request_header_target_and_response_bounds_cannot_be_disabled() {
    for limits in [
        HttpLimits {
            call_timeout: Duration::ZERO,
            ..Default::default()
        },
        HttpLimits {
            connect_timeout: Duration::ZERO,
            ..Default::default()
        },
        HttpLimits {
            response_bytes: 0,
            ..Default::default()
        },
        HttpLimits {
            call_timeout: Duration::MAX,
            ..Default::default()
        },
    ] {
        assert!(
            HttpClient::with_backend(scope(), limits, Arc::new(FakeHttpBackend::default()))
                .is_err()
        );
    }
    for (limits, kind) in [
        (
            HttpLimits {
                request_bytes: 1,
                ..Default::default()
            },
            HttpErrorKind::RequestLimit,
        ),
        (
            HttpLimits {
                target_bytes: 8,
                ..Default::default()
            },
            HttpErrorKind::RequestLimit,
        ),
        (
            HttpLimits {
                header_bytes: 8,
                ..Default::default()
            },
            HttpErrorKind::HeaderLimit,
        ),
    ] {
        let (client, backend) = fake(limits);
        let secret = Secret::new(TOKEN.into()).unwrap();
        let error = client
            .execute(
                request(client.scope(), HttpMethod::Post)
                    .json(&serde_json::json!({"title":"fixture"}))
                    .unwrap(),
                &client.scope().credentials(&secret),
            )
            .await
            .err()
            .unwrap();
        assert_eq!(error.kind, kind);
        assert_eq!(error.send, HttpSendState::NotSent);
        assert!(backend.calls().is_empty());
    }
    let scripts = vec![
        (
            Script::Response {
                status: 200,
                headers: vec![("content-length".into(), "9".into())],
                body: vec![BodyEvent::Pending],
            },
            HttpErrorKind::ResponseLimit,
        ),
        (
            Script::Response {
                status: 200,
                headers: vec![],
                body: vec![BodyEvent::Chunk(vec![1; 5]), BodyEvent::Chunk(vec![2; 5])],
            },
            HttpErrorKind::ResponseLimit,
        ),
        (
            Script::Response {
                status: 200,
                headers: vec![("x-large".into(), "x".repeat(2000))],
                body: vec![],
            },
            HttpErrorKind::HeaderLimit,
        ),
        (
            Script::Response {
                status: 200,
                headers: vec![("x-a".into(), "a".into()), ("x-b".into(), "b".into())],
                body: vec![],
            },
            HttpErrorKind::HeaderLimit,
        ),
    ];
    for (script, kind) in scripts {
        let (client, backend) = fake(HttpLimits {
            response_bytes: 8,
            header_bytes: 1000,
            max_headers: 1,
            ..Default::default()
        });
        backend.push(script);
        let secret = Secret::new(TOKEN.into()).unwrap();
        let error = client
            .execute(
                request(client.scope(), HttpMethod::Post),
                &client.scope().credentials(&secret),
            )
            .await
            .err()
            .unwrap();
        assert_eq!(error.kind, kind);
        assert_eq!(error.send, HttpSendState::MayHaveStarted);
        assert_eq!(backend.calls().len(), 1);
    }
}
#[tokio::test]
async fn redirects_errors_and_incomplete_or_timed_out_streams_are_never_retried_or_fabricated_as_empty_success()
 {
    for method in [HttpMethod::Get, HttpMethod::Post] {
        for status in [301, 302, 303, 307, 308] {
            let (client, backend) = fake(HttpLimits::default());
            backend.push(Script::Response {
                status,
                headers: vec![("location".into(), "https://other.invalid/api".into())],
                body: vec![BodyEvent::Pending],
            });
            backend.push(Script::json(200, "unexpected retry"));
            let secret = Secret::new(TOKEN.into()).unwrap();
            let error = client
                .execute(
                    request(client.scope(), method),
                    &client.scope().credentials(&secret),
                )
                .await
                .err()
                .unwrap();
            assert_eq!(error.kind, HttpErrorKind::Redirect);
            assert_eq!(backend.calls().len(), 1);
        }
    }
    for status in [401, 403, 404, 409, 429, 503] {
        let (client, backend) = fake(HttpLimits::default());
        backend.push(Script::json(status, "{\"error\":\"fixture\"}"));
        backend.push(Script::json(200, "unexpected retry"));
        let secret = Secret::new(TOKEN.into()).unwrap();
        let result = client
            .execute(
                request(client.scope(), HttpMethod::Post),
                &client.scope().credentials(&secret),
            )
            .await
            .unwrap();
        assert_eq!(result.status(), status);
        assert_eq!(backend.calls().len(), 1);
    }
    let (client, backend) = fake(HttpLimits {
        call_timeout: Duration::from_millis(10),
        ..Default::default()
    });
    let secret = Secret::new(TOKEN.into()).unwrap();
    for script in [
        Script::Pending,
        Script::Response {
            status: 200,
            headers: vec![],
            body: vec![BodyEvent::Chunk(b"partial".to_vec()), BodyEvent::Pending],
        },
    ] {
        backend.push(script);
        let error = client
            .execute(
                request(client.scope(), HttpMethod::Post),
                &client.scope().credentials(&secret),
            )
            .await
            .err()
            .unwrap();
        assert_eq!(error.kind, HttpErrorKind::Deadline);
        assert_eq!(error.send, HttpSendState::MayHaveStarted);
    }
    backend.push(Script::Response {
        status: 200,
        headers: vec![],
        body: vec![BodyEvent::Error(HttpError::not_sent(
            HttpErrorKind::Protocol,
        ))],
    });
    let error = client
        .execute(
            request(client.scope(), HttpMethod::Post),
            &client.scope().credentials(&secret),
        )
        .await
        .err()
        .unwrap();
    assert_eq!(error.send, HttpSendState::MayHaveStarted);
    assert_eq!(error.status, Some(200));
    assert_eq!(backend.calls().len(), 3);
    backend.push(Script::Response {
        status: 200,
        headers: vec![],
        body: (0..17).map(|_| BodyEvent::Chunk(vec![])).collect(),
    });
    let error = client
        .execute(
            request(client.scope(), HttpMethod::Get),
            &client.scope().credentials(&secret),
        )
        .await
        .err()
        .unwrap();
    assert_eq!(error.kind, HttpErrorKind::Protocol);
    assert_eq!(error.send, HttpSendState::MayHaveStarted);
    assert_eq!(backend.calls().len(), 4);
}

mod tls {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
        task::JoinHandle,
    };
    use tokio_rustls::{
        TlsAcceptor,
        rustls::{
            self,
            pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer},
        },
    };
    #[derive(Clone)]
    enum Reply {
        Bytes(Vec<u8>),
        Drop,
        StallHeaders,
        StallBody,
    }
    struct Server {
        base: String,
        root: Vec<u8>,
        connections: Arc<AtomicUsize>,
        requests: Arc<AtomicUsize>,
        authorized: Arc<AtomicBool>,
        task: JoinHandle<()>,
    }
    impl Drop for Server {
        fn drop(&mut self) {
            self.task.abort();
        }
    }
    // Match reqwest 0.12's selected ring backend in this loopback fixture.
    // Rustls deprecates ring for lacking PQ algorithms; verification is NOT
    // bypassed, and neither this test nor the transport claims PQ security.
    #[allow(
        deprecated,
        reason = "loopback fixture matches the pinned reqwest ring backend"
    )]
    fn fixture_crypto() -> rustls::crypto::CryptoProvider {
        rustls::crypto::ring::default_provider()
    }
    async fn server(host: &str, reply: Reply) -> Server {
        let certified = rcgen::generate_simple_self_signed(vec![host.into()]).unwrap();
        let root = certified.cert.der().to_vec();
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
            certified.signing_key.serialize_der(),
        ));
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(fixture_crypto()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![certified.cert.der().clone()], key)
            .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let connections = Arc::new(AtomicUsize::new(0));
        let requests = Arc::new(AtomicUsize::new(0));
        let authorized = Arc::new(AtomicBool::new(false));
        let (conns, reqs, auth) = (connections.clone(), requests.clone(), authorized.clone());
        let task = tokio::spawn(async move {
            loop {
                let Ok((socket, _)) = listener.accept().await else {
                    break;
                };
                conns.fetch_add(1, Ordering::SeqCst);
                let acceptor = acceptor.clone();
                let (reqs, auth, reply) = (reqs.clone(), auth.clone(), reply.clone());
                tokio::spawn(async move {
                    let Ok(mut socket) = acceptor.accept(socket).await else {
                        return;
                    };
                    let mut bytes = Vec::new();
                    let mut buffer = [0; 4096];
                    loop {
                        let Ok(n) = socket.read(&mut buffer).await else {
                            return;
                        };
                        if n == 0 {
                            return;
                        }
                        bytes.extend_from_slice(&buffer[..n]);
                        if bytes.len() > 64 * 1024 {
                            return;
                        }
                        if bytes.windows(4).any(|w| w == b"\r\n\r\n") {
                            break;
                        }
                    }
                    let text = String::from_utf8_lossy(&bytes);
                    auth.store(
                        text.lines().any(|line| {
                            line.eq_ignore_ascii_case(&format!("authorization: Bearer {TOKEN}"))
                        }),
                        Ordering::SeqCst,
                    );
                    reqs.fetch_add(1, Ordering::SeqCst);
                    match reply {
                        Reply::Bytes(reply) => {
                            let _ = socket.write_all(&reply).await;
                            let _ = socket.shutdown().await;
                        }
                        Reply::Drop => {}
                        Reply::StallHeaders => {
                            std::future::pending::<()>().await;
                        }
                        Reply::StallBody => {
                            let _=socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\npartial").await;
                            std::future::pending::<()>().await;
                        }
                    }
                });
            }
        });
        Server {
            base: format!("https://localhost:{port}/api"),
            root,
            connections,
            requests,
            authorized,
            task,
        }
    }
    fn trusted(server: &Server, limits: HttpLimits) -> HttpClient {
        HttpClient::live_with_additional_roots(
            HttpScope::from_connection("primary", &connection(&server.base)).unwrap(),
            limits,
            std::slice::from_ref(&server.root),
        )
        .unwrap()
    }
    fn ok() -> Reply {
        Reply::Bytes(
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}".to_vec(),
        )
    }
    #[tokio::test]
    async fn certificate_and_hostname_verification_stay_enabled_and_additional_roots_are_explicit()
    {
        let server = server("localhost", ok()).await;
        let scope = HttpScope::from_connection("primary", &connection(&server.base)).unwrap();
        let client = HttpClient::live(scope, HttpLimits::default()).unwrap();
        let secret = Secret::new(TOKEN.into()).unwrap();
        let error = client
            .execute(
                request(client.scope(), HttpMethod::Get),
                &client.scope().credentials(&secret),
            )
            .await
            .err()
            .unwrap();
        assert_eq!(error.kind, HttpErrorKind::Connect);
        assert_eq!(error.send, HttpSendState::NotSent);
        assert_eq!(server.requests.load(Ordering::SeqCst), 0);
        let client = trusted(&server, HttpLimits::default());
        let response = client
            .execute(
                request(client.scope(), HttpMethod::Get),
                &client.scope().credentials(&secret),
            )
            .await
            .unwrap();
        assert_eq!(response.body(), b"{}");
        assert!(server.authorized.load(Ordering::SeqCst));
        let wrong = super::tls::server("not-localhost.invalid", ok()).await;
        let client = trusted(&wrong, HttpLimits::default());
        let error = client
            .execute(
                request(client.scope(), HttpMethod::Get),
                &client.scope().credentials(&secret),
            )
            .await
            .err()
            .unwrap();
        assert_eq!(error.kind, HttpErrorKind::Connect);
        assert_eq!(wrong.requests.load(Ordering::SeqCst), 0);
    }
    #[tokio::test]
    async fn loopback_redirect_does_not_contact_another_listener_or_forward_authorization() {
        let sink = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = sink.local_addr().unwrap().port();
        let server=server("localhost",Reply::Bytes(format!("HTTP/1.1 302 Found\r\nLocation: https://localhost:{port}/api/steal\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into_bytes())).await;
        let client = trusted(&server, HttpLimits::default());
        let secret = Secret::new(TOKEN.into()).unwrap();
        let error = client
            .execute(
                request(client.scope(), HttpMethod::Post),
                &client.scope().credentials(&secret),
            )
            .await
            .err()
            .unwrap();
        assert_eq!(error.kind, HttpErrorKind::Redirect);
        assert_eq!(server.requests.load(Ordering::SeqCst), 1);
        assert!(
            tokio::time::timeout(Duration::from_millis(50), sink.accept())
                .await
                .is_err()
        );
    }
    #[tokio::test]
    async fn dropped_acknowledgements_are_not_retried_even_for_reads_and_connections_are_not_reused()
     {
        for method in [HttpMethod::Get, HttpMethod::Post] {
            let server = server("localhost", Reply::Drop).await;
            let client = trusted(&server, HttpLimits::default());
            let secret = Secret::new(TOKEN.into()).unwrap();
            let error = client
                .execute(
                    request(client.scope(), method),
                    &client.scope().credentials(&secret),
                )
                .await
                .err()
                .unwrap();
            assert_eq!(error.send, HttpSendState::MayHaveStarted);
            assert_eq!(server.requests.load(Ordering::SeqCst), 1);
            assert_eq!(server.connections.load(Ordering::SeqCst), 1);
            assert!(!error.to_string().contains(TOKEN));
            assert!(!error.to_string().contains("localhost"));
        }
        let server = server("localhost", ok()).await;
        let client = trusted(&server, HttpLimits::default());
        let secret = Secret::new(TOKEN.into()).unwrap();
        for _ in 0..2 {
            client
                .execute(
                    request(client.scope(), HttpMethod::Get),
                    &client.scope().credentials(&secret),
                )
                .await
                .unwrap();
        }
        assert_eq!(server.connections.load(Ordering::SeqCst), 2);
    }
    #[tokio::test]
    async fn overall_and_connect_deadlines_and_streaming_byte_limits_apply_to_real_tls_io() {
        let secret = Secret::new(TOKEN.into()).unwrap();
        for reply in [Reply::StallHeaders, Reply::StallBody] {
            let server = server("localhost", reply).await;
            let client = trusted(
                &server,
                HttpLimits {
                    call_timeout: Duration::from_millis(100),
                    connect_timeout: Duration::from_millis(50),
                    ..Default::default()
                },
            );
            let error = client
                .execute(
                    request(client.scope(), HttpMethod::Post),
                    &client.scope().credentials(&secret),
                )
                .await
                .err()
                .unwrap();
            assert_eq!(error.kind, HttpErrorKind::Deadline);
            assert_eq!(error.send, HttpSendState::MayHaveStarted);
            assert_eq!(server.requests.load(Ordering::SeqCst), 1);
        }
        let server=server("localhost",Reply::Bytes(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n8\r\n12345678\r\n8\r\nabcdefgh\r\n0\r\n\r\n".to_vec())).await;
        let client = trusted(
            &server,
            HttpLimits {
                response_bytes: 12,
                ..Default::default()
            },
        );
        let error = client
            .execute(
                request(client.scope(), HttpMethod::Post),
                &client.scope().credentials(&secret),
            )
            .await
            .err()
            .unwrap();
        assert_eq!(error.kind, HttpErrorKind::ResponseLimit);
        assert_eq!(error.send, HttpSendState::MayHaveStarted);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let stall = tokio::spawn(async move {
            let (_socket, _) = listener.accept().await.unwrap();
            std::future::pending::<()>().await;
        });
        let scope = HttpScope::from_connection(
            "primary",
            &connection(&format!("https://localhost:{port}/api")),
        )
        .unwrap();
        let client = HttpClient::live(
            scope,
            HttpLimits {
                connect_timeout: Duration::from_millis(30),
                call_timeout: Duration::from_secs(1),
                ..Default::default()
            },
        )
        .unwrap();
        let start = std::time::Instant::now();
        let error = client
            .execute(
                request(client.scope(), HttpMethod::Post),
                &client.scope().credentials(&secret),
            )
            .await
            .err()
            .unwrap();
        assert!(matches!(
            error.kind,
            HttpErrorKind::ConnectDeadline | HttpErrorKind::Deadline
        ));
        assert!(start.elapsed() < Duration::from_millis(800));
        stall.abort();
    }
}
