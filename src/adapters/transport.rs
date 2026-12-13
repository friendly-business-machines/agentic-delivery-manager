//! Bounded Pi-style JSONL RPC over an explicitly provided scoped child. No spawning,
//! installation, credential discovery or workflow decisions occur in this module.
//! Stream/process closure is transport evidence, NEVER backend-wide quiescence.
use super::{
    contracts::Sha256Digest,
    scope::{ScopeReference, ScopedChild},
};
use crate::run_store;
use serde_json::Value;
use std::{
    collections::{BTreeMap, VecDeque},
    fmt,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot, watch},
    task::JoinHandle,
};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureStage {
    BeforeWrite,
    Uncertain,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransportError {
    pub stage: FailureStage,
    pub message: &'static str,
}
impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message)
    }
}
impl std::error::Error for TransportError {}
type Outcome<T> = std::result::Result<T, TransportError>;
fn before(message: &'static str) -> TransportError {
    TransportError {
        stage: FailureStage::BeforeWrite,
        message,
    }
}
fn uncertain(message: &'static str) -> TransportError {
    TransportError {
        stage: FailureStage::Uncertain,
        message,
    }
}
#[derive(Debug, Clone)]
pub struct TransportOptions {
    pub record_bytes: usize,
    pub diagnostic_bytes: usize,
    pub events: usize,
    pub requests: usize,
    pub controls: usize,
    pub request_timeout: Duration,
    pub close_grace: Duration,
}
impl Default for TransportOptions {
    fn default() -> Self {
        Self {
            record_bytes: 1024 * 1024,
            diagnostic_bytes: 1024 * 1024,
            events: 128,
            requests: 32,
            controls: 8,
            request_timeout: Duration::from_secs(10),
            close_grace: Duration::from_secs(10),
        }
    }
}
impl TransportOptions {
    pub(crate) fn validate(&self) -> Outcome<()> {
        if [
            self.record_bytes,
            self.diagnostic_bytes,
            self.events,
            self.requests,
            self.controls,
        ]
        .into_iter()
        .any(|n| n == 0 || n > Semaphore::MAX_PERMITS)
            || self.request_timeout.is_zero()
            || self.close_grace.is_zero()
            || tokio::time::Instant::now()
                .checked_add(self.request_timeout)
                .is_none()
            || tokio::time::Instant::now()
                .checked_add(self.close_grace)
                .is_none()
        {
            return Err(before("invalid transport bounds"));
        }
        Ok(())
    }
}
struct Pending {
    reply: oneshot::Sender<Outcome<Value>>,
    deadline: tokio::time::Instant,
    written: bool,
    _permit: OwnedSemaphorePermit,
}
/// Irreversible local input fence. A new instance is NOT permission to resume or
/// start a scope. Old reservations keep the old, permanently closed instance.
#[derive(Clone)]
pub struct InputGate(Arc<AtomicBool>);
impl InputGate {
    pub fn new() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }
    pub fn close(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_closed(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}
impl Default for InputGate {
    fn default() -> Self {
        Self::new()
    }
}
struct Outbound {
    id: String,
    bytes: Vec<u8>,
    admission: Option<InputGate>,
}
/// Bounded, transport-owned identity/frame reserved BEFORE durable native input
/// admission. Dropping an unsent reservation writes nothing. Sending consumes it.
pub struct RpcReservation {
    peer: RpcPeer,
    id: String,
    bytes: Vec<u8>,
    permit: OwnedSemaphorePermit,
    control: bool,
    deadline: tokio::time::Instant,
}
impl std::fmt::Debug for RpcReservation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RpcReservation([private frame])")
    }
}
impl RpcReservation {
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn digest(&self) -> Sha256Digest {
        Sha256Digest::bytes(&self.bytes)
    }
    pub async fn send(self) -> Outcome<Value> {
        let Self {
            peer,
            id,
            bytes,
            permit,
            control,
            deadline,
        } = self;
        peer.send_reserved(id, bytes, permit, control, deadline, None)
            .await
    }
    /// A closed operation gate rejects still-queued normal input before writing.
    /// A frame already writing remains uncertain and needs native/scope stopping.
    pub async fn send_guarded(self, admission: InputGate) -> Outcome<Value> {
        let Self {
            peer,
            id,
            bytes,
            permit,
            control,
            deadline,
        } = self;
        peer.send_reserved(id, bytes, permit, control, deadline, Some(admission))
            .await
    }
}
struct RecordBuffer {
    bytes: Vec<u8>,
    limit: usize,
}
impl std::io::Write for RecordBuffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > self.limit.saturating_sub(self.bytes.len()) {
            return Err(std::io::Error::other("RPC record limit"));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn bounded_record(value: &Value, limit: usize) -> Outcome<Vec<u8>> {
    // Reject excessive depth and node/string sizes before recursive serialization.
    // The pending stack itself is bounded by the configured record/node budget.
    let mut stack = vec![(value, 0usize)];
    let mut nodes = 0usize;
    while let Some((value, depth)) = stack.pop() {
        nodes += 1;
        if depth > 128 || nodes > limit {
            return Err(before("RPC command exceeds depth/node bound"));
        }
        match value {
            Value::Array(values) => {
                if values.len() > limit.saturating_sub(nodes + stack.len()) {
                    return Err(before("RPC command exceeds node bound"));
                }
                stack.extend(values.iter().map(|value| (value, depth + 1)));
            }
            Value::Object(values) => {
                if values.len() > limit.saturating_sub(nodes + stack.len())
                    || values.keys().any(|key| key.len() > limit)
                {
                    return Err(before("RPC command exceeds node/key bound"));
                }
                stack.extend(values.values().map(|value| (value, depth + 1)));
            }
            Value::String(text) if text.len() > limit => {
                return Err(before("RPC command exceeds string bound"));
            }
            _ => {}
        }
    }
    let mut output = RecordBuffer {
        bytes: Vec::with_capacity(limit.min(8192)),
        limit,
    };
    serde_json::to_writer(&mut output, value)
        .map_err(|_| before("RPC command exceeds record bound or cannot encode"))?;
    Ok(output.bytes)
}
struct Shared {
    scope: ScopeReference,
    pid: u32,
    exit: watch::Sender<Option<NativeExit>>,
    options: TransportOptions,
    sequence: AtomicU64,
    pending: Mutex<BTreeMap<String, Pending>>,
    fault: watch::Sender<Option<TransportError>>,
    closing: watch::Sender<bool>,
    diagnostics: Mutex<VecDeque<u8>>,
}
impl Shared {
    fn fail(&self, message: &'static str) {
        self.fault.send_if_modified(|value| {
            if value.is_none() {
                *value = Some(uncertain(message));
                true
            } else {
                false
            }
        });
        self.closing.send_replace(true);
        if let Ok(mut pending) = self.pending.lock() {
            for (_, request) in std::mem::take(&mut *pending) {
                let _ = request.reply.send(Err(if request.written {
                    uncertain(message)
                } else {
                    before(message)
                }));
            }
        }
    }
    fn expired(&self) {
        let mut expired = vec![];
        if let Ok(mut pending) = self.pending.lock() {
            let now = tokio::time::Instant::now();
            let ids: Vec<_> = pending
                .iter()
                .filter(|(_, r)| r.deadline <= now)
                .map(|(id, _)| id.clone())
                .collect();
            for id in ids {
                if let Some(r) = pending.remove(&id) {
                    expired.push(r);
                }
            }
        }
        let mut written = false;
        for request in expired {
            written |= request.written;
            let _ = request.reply.send(Err(if request.written {
                uncertain("RPC deadline after possible write; reconcile")
            } else {
                before("RPC deadline before write")
            }));
        }
        if written {
            self.fail("RPC response deadline; native acceptance is uncertain");
        }
    }
    fn record(&self, value: Value, events: &mpsc::Sender<Value>) {
        if value.get("type").and_then(Value::as_str) == Some("response") {
            let Some(id) = value.get("id").and_then(Value::as_str) else {
                self.fail("RPC response has no correlated string identity");
                return;
            };
            let request = self.pending.lock().ok().and_then(|mut p| p.remove(id));
            if let Some(request) = request {
                let _ = request.reply.send(Ok(value));
            } else {
                self.fail("RPC response identity is not pending");
            }
        } else if events.try_send(value).is_err() {
            self.fail("RPC event capacity exhausted or consumer disconnected");
        }
    }
}
#[derive(Clone)]
pub struct RpcPeer {
    shared: Arc<Shared>,
    normal: mpsc::Sender<Outbound>,
    control: mpsc::Sender<Outbound>,
    requests: Arc<Semaphore>,
    controls: Arc<Semaphore>,
}
pub struct RpcEvents {
    scope: ScopeReference,
    input: mpsc::Receiver<Value>,
    fault: watch::Receiver<Option<TransportError>>,
}
impl RpcEvents {
    pub fn scope(&self) -> &ScopeReference {
        &self.scope
    }
    pub async fn next(&mut self) -> Outcome<Value> {
        loop {
            if let Some(error) = self.fault.borrow().clone() {
                return Err(error);
            }
            tokio::select! {biased; changed=self.fault.changed()=>{if changed.is_err(){return Err(uncertain("RPC event supervisor ended"));}},
            value=self.input.recv()=>return value.ok_or_else(||uncertain("RPC event stream closed")),}
        }
    }
}
/// Private output retention. Debug never prints native stderr or task content.
pub struct DiagnosticTail(Vec<u8>);
impl DiagnosticTail {
    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }
}
impl fmt::Debug for DiagnosticTail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DiagnosticTail([private output])")
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeExit {
    pub code: Option<i32>,
    pub signal: Option<i32>,
    pub core_dumped: bool,
}
impl NativeExit {
    pub(crate) fn from_status(status: std::process::ExitStatus) -> Self {
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            Self {
                code: status.code(),
                signal: status.signal(),
                core_dumped: status.core_dumped(),
            }
        }
        #[cfg(not(unix))]
        {
            Self {
                code: status.code(),
                signal: None,
                core_dumped: false,
            }
        }
    }
}
#[derive(Debug, Clone)]
pub struct TransportClose {
    pub scope: ScopeReference,
    pub exit: Option<NativeExit>,
}
pub struct RpcOwner {
    shared: Arc<Shared>,
    task: Option<JoinHandle<TransportClose>>,
}
impl RpcOwner {
    pub async fn close(mut self) -> Outcome<TransportClose> {
        self.shared.closing.send_replace(true);
        self.task
            .take()
            .unwrap()
            .await
            .map_err(|_| uncertain("RPC process supervisor failed"))
    }
}
impl Drop for RpcOwner {
    fn drop(&mut self) {
        self.shared.closing.send_replace(true);
    }
}
impl RpcPeer {
    /// Own the I/O of an already scoped, fully piped child. Scope supervision and
    /// effect admission remain with the trusted provider and operation service.
    pub fn attach(
        mut child: ScopedChild,
        options: TransportOptions,
    ) -> Outcome<(Self, RpcEvents, RpcOwner)> {
        tokio::runtime::Handle::try_current()
            .map_err(|_| before("RPC transport requires a Tokio runtime"))?;
        options.validate()?;
        let input = child
            .child
            .stdin
            .take()
            .ok_or_else(|| uncertain("scoped child stdin is not piped"))?;
        let output = child
            .child
            .stdout
            .take()
            .ok_or_else(|| uncertain("scoped child stdout is not piped"))?;
        let errors = child
            .child
            .stderr
            .take()
            .ok_or_else(|| uncertain("scoped child stderr is not piped"))?;
        let (normal, normal_rx) = mpsc::channel(options.requests);
        let (control, control_rx) = mpsc::channel(options.controls);
        let (events, event_rx) = mpsc::channel(options.events);
        let shared = Arc::new(Shared {
            scope: child.scope.clone(),
            pid: child
                .child
                .id()
                .ok_or_else(|| uncertain("scoped RPC child has no process identity"))?,
            options: options.clone(),
            exit: watch::channel(None).0,
            sequence: AtomicU64::new(1),
            pending: Mutex::new(BTreeMap::new()),
            fault: watch::channel(None).0,
            closing: watch::channel(false).0,
            diagnostics: Mutex::new(VecDeque::new()),
        });
        let reader = tokio::spawn(read_stdout(output, shared.clone(), events));
        let writer = tokio::spawn(write_stdin(input, shared.clone(), normal_rx, control_rx));
        let stderr = tokio::spawn(read_stderr(errors, shared.clone()));
        let timer = tokio::spawn(expire_pending(shared.clone()));
        let supervisor_shared = shared.clone();
        let mut closing = shared.closing.subscribe();
        let task = tokio::spawn(async move {
            let deadline;
            let exit = tokio::select! {
                status = child.child.wait() => {
                    deadline = tokio::time::Instant::now() + options.close_grace;
                    status.ok().map(NativeExit::from_status)
                },
                _ = async { let _ = closing.wait_for(|value| *value).await; } => {
                    deadline = tokio::time::Instant::now() + options.close_grace;
                    tokio::time::timeout_at(deadline, child.child.wait()).await.ok()
                        .and_then(|result| result.ok()).map(NativeExit::from_status)
                },
            };
            supervisor_shared.exit.send_replace(exit.clone());
            supervisor_shared.closing.send_replace(true);
            // Drain final bytes rather than treating parent exit as completion.
            let handles = [reader, writer, stderr, timer];
            for mut handle in handles {
                if tokio::time::timeout_at(deadline, &mut handle)
                    .await
                    .is_err()
                {
                    handle.abort();
                }
            }
            supervisor_shared.fail("RPC process/transport closed; inspect native scope");
            TransportClose {
                scope: child.scope,
                exit,
            }
        });
        let peer = Self {
            shared: shared.clone(),
            normal,
            control,
            requests: Arc::new(Semaphore::new(options.requests)),
            controls: Arc::new(Semaphore::new(options.controls)),
        };
        Ok((
            peer,
            RpcEvents {
                scope: shared.scope.clone(),
                input: event_rx,
                fault: shared.fault.subscribe(),
            },
            RpcOwner {
                shared,
                task: Some(task),
            },
        ))
    }
    pub fn pending_requests(&self) -> usize {
        self.shared
            .pending
            .lock()
            .map(|requests| requests.len())
            .unwrap_or(0)
    }
    /// Original scoped child PID, not a liveness or quiescence claim. Its scope's
    /// native generation must accompany it wherever identity evidence is kept.
    pub fn process_id(&self) -> u32 {
        self.shared.pid
    }
    /// An attributable child wait result, never descendant/remote-work proof.
    pub fn exit(&self) -> Option<NativeExit> {
        self.shared.exit.borrow().clone()
    }
    pub async fn exited(&self) -> Option<NativeExit> {
        let mut exit = self.shared.exit.subscribe();
        if exit.wait_for(|value| value.is_some()).await.is_err() {
            return None;
        }
        exit.borrow().clone()
    }
    pub fn scope(&self) -> &ScopeReference {
        &self.shared.scope
    }
    pub fn fault(&self) -> Option<TransportError> {
        self.shared.fault.borrow().clone()
    }
    pub fn diagnostic_tail(&self) -> DiagnosticTail {
        DiagnosticTail(
            self.shared
                .diagnostics
                .lock()
                .map(|v| v.iter().copied().collect())
                .unwrap_or_default(),
        )
    }
    pub fn diagnostic_digest(&self) -> Sha256Digest {
        Sha256Digest::bytes(&self.diagnostic_tail().into_bytes())
    }
    pub async fn request(&self, payload: Value) -> Outcome<Value> {
        self.reserve_kind(payload, false)?.send().await
    }
    pub async fn control(&self, payload: Value) -> Outcome<Value> {
        self.reserve_kind(payload, true)?.send().await
    }
    pub fn reserve(&self, payload: Value) -> Outcome<RpcReservation> {
        self.reserve_kind(payload, false)
    }
    fn reserve_kind(&self, mut payload: Value, control: bool) -> Outcome<RpcReservation> {
        if *self.shared.closing.borrow() {
            return Err(before("RPC transport is closing"));
        }
        let budget = if control {
            &self.controls
        } else {
            &self.requests
        };
        let permit = budget
            .clone()
            .try_acquire_owned()
            .map_err(|_| before("RPC pending-request capacity exhausted"))?;
        let object = payload
            .as_object_mut()
            .ok_or_else(|| before("RPC command must be an object"))?;
        if object.contains_key("id")
            || object
                .get("type")
                .and_then(Value::as_str)
                .is_none_or(|s| s.is_empty())
        {
            return Err(before(
                "RPC command requires type and transport-owned identity",
            ));
        }
        let sequence = self
            .shared
            .sequence
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_add(1))
            .map_err(|_| before("RPC identities exhausted"))?;
        let id = format!("adm-{sequence}");
        object.insert("id".into(), Value::String(id.clone()));
        let mut bytes = bounded_record(&payload, self.shared.options.record_bytes)?;
        bytes.push(b'\n');
        Ok(RpcReservation {
            peer: self.clone(),
            id,
            bytes,
            permit,
            control,
            deadline: tokio::time::Instant::now() + self.shared.options.request_timeout,
        })
    }
    async fn send_reserved(
        &self,
        id: String,
        bytes: Vec<u8>,
        permit: OwnedSemaphorePermit,
        control: bool,
        deadline: tokio::time::Instant,
        admission: Option<InputGate>,
    ) -> Outcome<Value> {
        if *self.shared.closing.borrow() || tokio::time::Instant::now() >= deadline {
            return Err(before("reserved RPC frame closed or expired before write"));
        }
        let (reply, response) = oneshot::channel();
        let pending = Pending {
            reply,
            deadline,
            written: false,
            _permit: permit,
        };
        self.shared
            .pending
            .lock()
            .map_err(|_| before("RPC pending state unavailable"))?
            .insert(id.clone(), pending);
        let sender = if control { &self.control } else { &self.normal };
        if sender
            .try_send(Outbound {
                id: id.clone(),
                bytes,
                admission,
            })
            .is_err()
        {
            self.shared
                .pending
                .lock()
                .map_err(|_| before("RPC pending state unavailable"))?
                .remove(&id);
            return Err(before("RPC write queue unavailable"));
        }
        response
            .await
            .map_err(|_| uncertain("RPC response waiter closed; reconcile"))?
    }
}
async fn read_stdout(
    mut input: tokio::process::ChildStdout,
    shared: Arc<Shared>,
    events: mpsc::Sender<Value>,
) {
    let mut chunk = [0; 8192];
    let mut buffer = Vec::new();
    let mut batches = 0usize;
    loop {
        let count = match input.read(&mut chunk).await {
            Ok(0) => {
                shared.fail(if buffer.is_empty() {
                    "RPC stdout reached EOF"
                } else {
                    "truncated JSONL record at EOF"
                });
                break;
            }
            Ok(n) => n,
            Err(_) => {
                shared.fail("RPC stdout read failed");
                break;
            }
        };
        batches = batches.wrapping_add(1);
        if batches.is_multiple_of(32) {
            tokio::task::yield_now().await;
        }
        if shared.fault.borrow().is_some() {
            continue;
        }
        for byte in &chunk[..count] {
            if *byte == b'\n' {
                if buffer.last() == Some(&b'\r') {
                    buffer.pop();
                }
                let value = run_store::decode::<Value>(&buffer);
                buffer.clear();
                match value {
                    Ok(value) if value.is_object() => shared.record(value, &events),
                    _ => shared.fail("malformed, duplicate-key or nonobject JSONL record"),
                }
            } else if buffer.len() >= shared.options.record_bytes {
                shared.fail("RPC stdout record exceeds bound");
                buffer.clear();
                break;
            } else {
                buffer.push(*byte);
            }
            if shared.fault.borrow().is_some() {
                buffer.clear();
                break;
            }
        }
    }
}
async fn write_stdin(
    mut output: tokio::process::ChildStdin,
    shared: Arc<Shared>,
    mut normal: mpsc::Receiver<Outbound>,
    mut controls: mpsc::Receiver<Outbound>,
) {
    let mut closing = shared.closing.subscribe();
    loop {
        let next = tokio::select! {biased;_ = closing.wait_for(|closed|*closed)=>break,value=controls.recv()=>value,value=normal.recv()=>value};
        let Some(next) = next else {
            break;
        };
        let pending = shared.pending.lock().ok().is_some_and(|mut map| {
            if next.admission.as_ref().is_some_and(InputGate::is_closed)
                || map
                    .get(&next.id)
                    .is_some_and(|pending| tokio::time::Instant::now() >= pending.deadline)
            {
                if let Some(pending) = map.remove(&next.id) {
                    let _ = pending.reply.send(Err(before(
                        "operation admission closed or deadline expired before queued frame write",
                    )));
                }
                false
            } else if let Some(pending) = map.get_mut(&next.id) {
                pending.written = true;
                true
            } else {
                false
            }
        });
        if !pending {
            continue;
        }
        let result = tokio::select! {biased;_ = closing.wait_for(|closed|*closed)=>break,result=output.write_all(&next.bytes)=>result};
        if result.is_err() {
            shared.fail("RPC stdin write failed; acceptance uncertain");
            break;
        }
        if output.flush().await.is_err() {
            shared.fail("RPC stdin flush failed; acceptance uncertain");
            break;
        }
    }
    // EOF requests orderly native shutdown; it is not a suspension proof.
}
async fn read_stderr(mut input: tokio::process::ChildStderr, shared: Arc<Shared>) {
    let mut chunk = [0; 8192];
    let mut batches = 0usize;
    loop {
        match input.read(&mut chunk).await {
            Ok(0) => break,
            Ok(n) => {
                if let Ok(mut tail) = shared.diagnostics.lock() {
                    for byte in &chunk[..n] {
                        if tail.len() == shared.options.diagnostic_bytes {
                            tail.pop_front();
                        }
                        tail.push_back(*byte);
                    }
                }
            }
            Err(_) => {
                shared.fail("RPC stderr read failed");
                break;
            }
        }
        batches = batches.wrapping_add(1);
        if batches.is_multiple_of(32) {
            tokio::task::yield_now().await;
        }
    }
}
async fn expire_pending(shared: Arc<Shared>) {
    let mut closing = shared.closing.subscribe();
    let mut interval = tokio::time::interval(Duration::from_millis(5));
    loop {
        tokio::select! {biased;_=closing.wait_for(|closed|*closed)=>break,_=interval.tick()=>shared.expired()}
    }
}
