//! Independently owned initial Pi prompt submission and event subscription.
//! No spawning, graph scheduling, outcome routing, or scope-proof shortcut.
use super::{
    events::{TurnEvents, TurnSnapshot},
    prompt::PromptMessage,
};
use crate::{
    adapters::{
        contracts::OperationBinding,
        inputs::*,
        journal::AdapterJournal,
        ledger::{NativeBinding, OperationRecord, ProcessIdentity},
        transport::{FailureStage, InputGate, RpcEvents, RpcPeer, RpcReservation},
    },
    runner::{ports::DispatchRequest, records::Result},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::{
    sync::{mpsc, watch},
    task::JoinHandle,
};
pub struct TurnConfig {
    pub request: DispatchRequest,
    pub record: OperationRecord,
    pub journal: Arc<AdapterJournal>,
    pub native: NativeBinding,
    pub history_cursor: Option<String>,
    pub prompt_bytes: usize,
    /// Captured/retained by the native controller BEFORE deferred setup begins.
    /// Closing this also fences frames already queued behind priority controls.
    pub admission: InputGate,
}
#[derive(Clone)]
pub struct PiTurnClient {
    status: watch::Receiver<TurnSnapshot>,
    admission: InputGate,
}
impl PiTurnClient {
    pub fn snapshot(&self) -> TurnSnapshot {
        self.status.borrow().clone()
    }
    pub async fn changed(&mut self) -> Result<TurnSnapshot> {
        self.status
            .changed()
            .await
            .map_err(|_| "Pi turn supervisor ended")?;
        Ok(self.snapshot())
    }
    pub fn close_admission(&self) {
        self.admission.close();
    }
}
/// Must be held by the adapter owner, not an ordinary runner client. Closing this
/// owner stops protocol tasks only and is NEVER a native/scope quiescence proof.
pub struct PiTurnOwner {
    submit: Option<JoinHandle<()>>,
    pump: Option<JoinHandle<()>>,
    admission: InputGate,
}
impl PiTurnOwner {
    pub async fn close(mut self) {
        self.admission.close();
        for handle in [&mut self.submit, &mut self.pump] {
            if let Some(handle) = handle.take() {
                handle.abort();
                let _ = handle.await;
            }
        }
    }
}
impl Drop for PiTurnOwner {
    fn drop(&mut self) {
        self.admission.close();
        if let Some(task) = &self.submit {
            task.abort();
        }
        if let Some(task) = &self.pump {
            task.abort();
        }
    }
}
enum Update {
    Accepted(InputAcceptance),
    Problem(&'static str),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptReply {
    Accepted(InputAcceptance),
    Rejected,
}
pub fn parse_prompt_reply(value: Value, reference: &str) -> Result<PromptReply> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Reply {
        r#type: String,
        id: String,
        command: String,
        success: bool,
        data: Option<Value>,
        error: Option<String>,
    }
    let reply: Reply =
        serde_json::from_value(value).map_err(|_| "incompatible Pi prompt response")?;
    if reply.r#type != "response" || reply.id != reference || reply.command != "prompt" {
        return Err("foreign Pi prompt response".into());
    }
    if !reply.success {
        if reply.data.is_some() {
            return Err("contradictory Pi prompt rejection".into());
        }
        return Ok(PromptReply::Rejected);
    }
    if reply.error.is_some() {
        return Err("contradictory Pi prompt acceptance".into());
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Data {
        disposition: String,
    }
    let data: Data =
        serde_json::from_value(reply.data.ok_or("Pi prompt response lacks disposition")?)
            .map_err(|_| "incompatible Pi prompt disposition")?;
    let accepted = match data.disposition.as_str() {
        "started" => InputAcceptance::Started,
        "queued" => InputAcceptance::Queued,
        "handled" => InputAcceptance::Handled,
        _ => return Err("unsupported Pi prompt disposition".into()),
    };
    Ok(PromptReply::Accepted(accepted))
}
pub async fn start(
    config: TurnConfig,
    peer: RpcPeer,
    events: RpcEvents,
) -> Result<(PiTurnClient, PiTurnOwner)> {
    if config.admission.is_closed() || events.scope() != peer.scope() {
        return Err(
            "Pi input admission closed or event subscription belongs to another scope".into(),
        );
    }
    // Large frozen-skill equality/hashing never runs in a service/controller lock
    // or on the event pump. This verifies the supplied prompt against its intent.
    let (config, prompt) = tokio::task::spawn_blocking(move || -> Result<_> {
        let binding = OperationBinding::bind(&config.request, &config.record.launch)?;
        if !binding.same_payload(&config.record.binding)
            || binding.epoch() != config.record.binding.epoch()
            || config.record.current_input().is_some()
        {
            return Err("Pi initial input requires original immutable unsubmitted intent".into());
        }
        let prompt = if config.record.continuations.is_empty() {
            PromptMessage::render(&config.request, config.prompt_bytes)?
        } else {
            PromptMessage::continuation(
                &config.request,
                config.record.continuations.len(),
                config.prompt_bytes,
            )?
        };
        Ok((config, prompt))
    })
    .await
    .map_err(|_| "Pi frozen prompt verification worker failed")??;
    if config.admission.is_closed() || &config.native.scope != peer.scope() {
        return Err("Pi prompt scope/admission changed".into());
    }
    config.native.scope.verify(&config.record.binding)?;
    let model = config
        .record
        .launch
        .model
        .clone()
        .ok_or("Pi turn lacks approved model route")?;
    let message: Arc<str> = Arc::from(prompt.into_text());
    let frame = peer
        .reserve(json!({"type":"prompt","message":message.as_ref(),"streamingBehavior":"followUp"}))
        .map_err(|_| "cannot reserve bounded Pi prompt frame")?;
    let input = NativeInput {
        version: 1,
        reference: frame.id().into(),
        scope: peer.scope().clone(),
        payload: frame.digest(),
        history_cursor: config.history_cursor.clone(),
        observed: false,
        state: InputState::Admitting,
    };
    input.verify(&config.record.binding)?;
    let mut native = config.native.clone();
    native.process = Some(ProcessIdentity {
        pid: peer.process_id(),
        generation: peer.scope().native_generation.clone(),
    });
    native.request_reference = Some(input.reference.clone());
    native.verify(&config.record.binding)?;
    if native.session.is_none() || native.session_file.is_none() {
        return Err("Pi turn requires verified explicit native session/file".into());
    }
    let mut state = TurnEvents::new(message, model);
    state.bind(&input)?;
    let (status, status_rx) = watch::channel(state.snapshot());
    let (updates, update_rx) = mpsc::channel(8);
    let gate = config.admission.clone();
    // Subscription is installed and bound before the submission task can admit
    // or write input. Fast messages preceding the RPC response remain buffered.
    let pump = tokio::spawn(pump(
        events,
        state,
        update_rx,
        status,
        PumpLedger {
            journal: config.journal.clone(),
            key: config.request.key.clone(),
            input: input.clone(),
            gate: gate.clone(),
        },
    ));
    let submit = tokio::spawn(submit(config, native, input, frame, updates));
    Ok((
        PiTurnClient {
            status: status_rx,
            admission: gate.clone(),
        },
        PiTurnOwner {
            submit: Some(submit),
            pump: Some(pump),
            admission: gate,
        },
    ))
}
async fn submit(
    config: TurnConfig,
    native: NativeBinding,
    input: NativeInput,
    frame: RpcReservation,
    updates: mpsc::Sender<Update>,
) {
    let key = config.request.key;
    let epoch = config.request.epoch;
    let journal = &config.journal;
    if journal.accepted(key.clone(), epoch, native).await.is_err() {
        config.admission.close();
        let _ = updates
            .send(Update::Problem(
                "Pi native identity persistence failed before input",
            ))
            .await;
        return;
    }
    if journal
        .admit_input(key.clone(), epoch, input.clone())
        .await
        .is_err()
    {
        // We still own an UNSENT, single-use reservation even when the metadata
        // acknowledgement was lost. Never write it on a registration error.
        config.admission.close();
        let _ = journal
            .report_input(key, input.identity(), Some(InputState::NeverWritten))
            .await;
        let _ = updates
            .send(Update::Problem(
                "Pi input registration failed before frame write",
            ))
            .await;
        return;
    }
    let result = frame.send_guarded(config.admission.clone()).await;
    let (state, update) = match result {
        Ok(value) => match parse_prompt_reply(value, &input.reference) {
            Ok(PromptReply::Accepted(disposition)) => (
                InputState::Accepted { disposition },
                Update::Accepted(disposition),
            ),
            Ok(PromptReply::Rejected) => (
                InputState::Rejected,
                Update::Problem("Pi rejected input; no workflow outcome established"),
            ),
            Err(_) => (
                InputState::Unknown {
                    reason: "incompatible Pi input acknowledgement".into(),
                },
                Update::Problem("incompatible Pi input acknowledgement"),
            ),
        },
        Err(error) if error.stage == FailureStage::BeforeWrite => (
            InputState::NeverWritten,
            Update::Problem("Pi input frame was not written"),
        ),
        Err(_) => (
            InputState::Unknown {
                reason: "Pi input acceptance uncertain; inspection required".into(),
            },
            Update::Problem("Pi input acceptance uncertain; never replay automatically"),
        ),
    };
    if journal
        .report_input(key, input.identity(), Some(state))
        .await
        .is_err()
    {
        config.admission.close();
        let _ = updates
            .send(Update::Problem("Pi input disposition persistence failed"))
            .await;
        return;
    }
    let _ = updates.send(update).await;
}
struct PumpLedger {
    journal: Arc<AdapterJournal>,
    key: crate::runner::ports::OperationKey,
    input: NativeInput,
    gate: InputGate,
}
async fn pump(
    mut events: RpcEvents,
    mut state: TurnEvents,
    mut updates: mpsc::Receiver<Update>,
    status: watch::Sender<TurnSnapshot>,
    ledger: PumpLedger,
) {
    let PumpLedger {
        journal,
        key,
        input,
        gate,
    } = ledger;
    let mut updates_open = true;
    loop {
        tokio::select! {biased;
            update=updates.recv(),if updates_open=>match update {
                Some(Update::Accepted(disposition))=>{if state.accepted(disposition).is_err(){state.problem("contradictory Pi prompt disposition");}else if disposition==InputAcceptance::Handled{state.problem("Pi handled input without a workflow result");}},
                Some(Update::Problem(reason))=>state.problem(reason),None=>updates_open=false,
            },
            event=events.next()=>match event {
                Ok(event)=>match state.observe(event){
                    Ok(true)=>{if journal.report_input(key.clone(),input.identity(),None).await.is_err(){state.problem("Pi input attribution persistence failed");}},
                    Ok(false)=>{},Err(_)=>state.problem("incompatible/foreign Pi event; no workflow result established"),
                },
                Err(_)=>{state.problem("Pi event transport lost; scope inspection required");gate.close();status.send_replace(state.snapshot());break;},
            },
        }
        let snapshot = state.snapshot();
        if snapshot.problem.is_some() {
            gate.close();
        }
        status.send_replace(snapshot);
    }
}
