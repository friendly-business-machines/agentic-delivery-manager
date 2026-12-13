//! Scripted in-memory one-exchange backend. Never constructs or falls back to
//! a live client; records request metadata but never credential/header values.
use super::*;
use std::{collections::VecDeque, sync::Mutex};
pub enum BodyEvent {
    Chunk(Vec<u8>),
    Delay(Duration),
    Error(HttpError),
    Pending,
}
pub enum Script {
    Response {
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<BodyEvent>,
    },
    Error(HttpError),
    Pending,
}
impl Script {
    pub fn json(status: u16, body: &str) -> Self {
        Self::Response {
            status,
            headers: vec![("content-type".into(), "application/json".into())],
            body: vec![BodyEvent::Chunk(body.as_bytes().to_vec())],
        }
    }
}
#[derive(Clone)]
pub struct RecordedCall {
    pub method: HttpMethod,
    pub target: HttpTarget,
    pub body: Vec<u8>,
    pub api_version: Option<String>,
    pub authentication: HttpAuthentication,
}
impl fmt::Debug for RecordedCall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecordedHttpCall")
            .field("method", &self.method)
            .field("scope", &self.target.fingerprint())
            .finish_non_exhaustive()
    }
}
#[derive(Default)]
pub struct FakeHttpBackend {
    scripts: Mutex<VecDeque<Script>>,
    calls: Mutex<Vec<RecordedCall>>,
}
impl FakeHttpBackend {
    pub fn push(&self, script: Script) {
        self.scripts
            .lock()
            .expect("fake script mutex")
            .push_back(script)
    }
    pub fn calls(&self) -> Vec<RecordedCall> {
        self.calls.lock().expect("fake call mutex").clone()
    }
}
impl HttpBackend for FakeHttpBackend {
    fn exchange<'a>(&'a self, attempt: HttpAttempt<'a>) -> HttpFuture<'a, HttpIncoming> {
        Box::pin(async move {
            self.calls
                .lock()
                .map_err(|_| HttpError::not_sent(HttpErrorKind::Unscripted))?
                .push(RecordedCall {
                    method: attempt.request.method,
                    target: attempt.request.target.clone(),
                    body: attempt.request.body.clone(),
                    api_version: attempt.request.github_version.clone(),
                    authentication: attempt.authentication(),
                });
            let script = self
                .scripts
                .lock()
                .map_err(|_| HttpError::not_sent(HttpErrorKind::Unscripted))?
                .pop_front();
            match script {
                Some(Script::Response {
                    status,
                    headers,
                    body,
                }) => Ok(HttpIncoming {
                    status,
                    headers,
                    body: Box::new(FakeBody(body.into())),
                }),
                Some(Script::Error(error)) => Err(error),
                Some(Script::Pending) => std::future::pending().await,
                None => Err(HttpError::not_sent(HttpErrorKind::Unscripted)),
            }
        })
    }
}
struct FakeBody(VecDeque<BodyEvent>);
impl HttpBody for FakeBody {
    fn next_chunk(&mut self) -> HttpFuture<'_, Option<Vec<u8>>> {
        Box::pin(async move {
            loop {
                match self.0.pop_front() {
                    Some(BodyEvent::Chunk(bytes)) => return Ok(Some(bytes)),
                    Some(BodyEvent::Delay(duration)) => tokio::time::sleep(duration).await,
                    Some(BodyEvent::Error(error)) => return Err(error),
                    Some(BodyEvent::Pending) => return std::future::pending().await,
                    None => return Ok(None),
                }
            }
        })
    }
}
