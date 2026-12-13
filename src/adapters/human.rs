//! Library gateway for declared durable workflow questions. No UI, stdin reader,
//! permission escalation, second question store or implicit approval exists here.
use crate::runner::{
    Handle,
    ports::{Control, HumanChoice},
    records::*,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PendingQuestion {
    pub run: RunId,
    pub revision: u64,
    pub question: QuestionId,
    pub visit: VisitId,
    pub node: String,
    pub context: VisitContext,
    pub lineage: Vec<Branch>,
    pub prompt: String,
    pub choices: BTreeMap<String, String>,
}
impl std::fmt::Debug for PendingQuestion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingQuestion")
            .field("run", &self.run)
            .field("revision", &self.revision)
            .field("question", &self.question)
            .field("visit", &self.visit)
            .finish_non_exhaustive()
    }
}
impl PendingQuestion {
    pub fn answer(&self, choice: impl Into<String>) -> Result<HumanAnswer> {
        let choice = choice.into();
        if !self.choices.contains_key(&choice) {
            return Err("choice is not declared for this question".into());
        }
        Ok(HumanAnswer {
            run: self.run.clone(),
            revision: self.revision,
            question: self.question.clone(),
            visit: self.visit.clone(),
            choice,
        })
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PendingQuestions {
    pub run: RunId,
    pub revision: u64,
    pub controller_ready: bool,
    pub problem: Option<String>,
    pub phase: Phase,
    pub questions: Vec<PendingQuestion>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HumanAnswer {
    pub run: RunId,
    pub revision: u64,
    pub question: QuestionId,
    pub visit: VisitId,
    pub choice: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AnswerReceipt {
    pub run: RunId,
    pub revision: u64,
    pub question: QuestionId,
    pub visit: VisitId,
    pub choice: String,
}
#[derive(Clone)]
pub struct HumanGateway {
    handle: Handle,
}
impl HumanGateway {
    pub fn new(handle: Handle) -> Self {
        Self { handle }
    }
    /// Last confirmed committed state. Readiness/problem remain visible: a
    /// restored phase alone is not proof that native siblings reconciled.
    pub fn pending(&self) -> PendingQuestions {
        let status = self.handle.status();
        let run = &status.view.header.run;
        let state = &status.view.state;
        let questions = state
            .questions
            .values()
            .filter(|question| question.answer.is_none())
            .filter_map(|question| {
                let visit = state.visits.get(&question.visit)?;
                Some(PendingQuestion {
                    run: run.clone(),
                    revision: state.revision,
                    question: question.id.clone(),
                    visit: question.visit.clone(),
                    node: visit.node.clone(),
                    context: visit.context.clone(),
                    lineage: visit.lineage.clone(),
                    prompt: question.question.clone(),
                    choices: question.choices.clone(),
                })
            })
            .collect();
        PendingQuestions {
            run: run.clone(),
            revision: state.revision,
            controller_ready: status.ready,
            problem: status.problem,
            phase: state.phase.clone(),
            questions,
        }
    }
    pub async fn changed(&mut self) -> Result<PendingQuestions> {
        self.handle.changed().await?;
        Ok(self.pending())
    }
    /// None means EOF/disconnection/no selection: NO control is submitted.
    /// Success means the existing durable Control::Choice path acknowledged its
    /// commit, not that queueing or a frontend callback succeeded. An older
    /// revision is valid if the SAME question/visit remains pending; sibling
    /// commits must not turn a valid explicit answer into an answer to a new visit.
    pub async fn submit(&self, input: Option<HumanAnswer>) -> Result<Option<AnswerReceipt>> {
        let Some(input) = input else {
            return Ok(None);
        };
        let snapshot = self.pending();
        if input.run != snapshot.run || input.revision == 0 || input.revision > snapshot.revision {
            return Err("answer names a foreign run or uncommitted revision".into());
        }
        if snapshot.problem.is_some() {
            return Err(
                "controller cannot confirm durable progress; inspect/recover before answering"
                    .into(),
            );
        }
        let question = snapshot
            .questions
            .iter()
            .find(|question| question.question == input.question && question.visit == input.visit)
            .ok_or("obsolete or already answered question/visit")?;
        if !question.choices.contains_key(&input.choice) {
            return Err("choice is not declared for this question".into());
        }
        let view = self
            .handle
            .control(Control::Choice(HumanChoice {
                run: input.run.clone(),
                question: input.question.clone(),
                visit: input.visit.clone(),
                choice: input.choice.clone(),
            }))
            .await?;
        Ok(Some(AnswerReceipt {
            run: input.run,
            revision: view.state.revision,
            question: input.question,
            visit: input.visit,
            choice: input.choice,
        }))
    }
}
