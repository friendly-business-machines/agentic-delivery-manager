//! Finite per-operation native request budget. Mutation grants are one-shot;
//! metadata/verification reads share the same deadline and request ceiling.
use super::{
    Operation,
    classification::{RequestRole, ResponseContext},
};
use std::{fmt, sync::Mutex};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetErrorKind {
    Deadline,
    Requests,
    SecondMutation,
    UndeclaredMutation,
}
#[derive(Debug, Clone, Copy)]
pub struct BudgetError {
    pub kind: BudgetErrorKind,
    pub prior_mutation: bool,
}
impl fmt::Display for BudgetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "provider budget {:?}", self.kind)
    }
}
#[derive(Debug, Clone, Copy)]
pub struct RequestGrant {
    pub sequence: u16,
    pub context: ResponseContext,
}
struct State {
    count: u16,
    mutation: bool,
}
pub struct OperationBudget {
    operation: Operation,
    maximum: u16,
    deadline: tokio::time::Instant,
    state: Mutex<State>,
}
impl OperationBudget {
    pub fn new(
        operation: Operation,
        maximum: u16,
        deadline: tokio::time::Instant,
    ) -> Result<Self, String> {
        if maximum == 0 {
            return Err("provider request budget must be positive".into());
        }
        Ok(Self {
            operation,
            maximum,
            deadline,
            state: Mutex::new(State {
                count: 0,
                mutation: false,
            }),
        })
    }
    pub fn deadline(&self) -> tokio::time::Instant {
        self.deadline
    }
    pub fn prior_mutation(&self) -> bool {
        self.state.lock().map_or(true, |s| s.mutation)
    }
    pub fn requests(&self) -> u16 {
        self.state.lock().map_or(self.maximum, |s| s.count)
    }
    pub fn grant(&self, role: RequestRole) -> Result<RequestGrant, BudgetError> {
        let mut state = self.state.lock().map_err(|_| BudgetError {
            kind: BudgetErrorKind::Requests,
            prior_mutation: true,
        })?;
        let error = |kind| BudgetError {
            kind,
            prior_mutation: state.mutation,
        };
        if tokio::time::Instant::now() >= self.deadline {
            return Err(error(BudgetErrorKind::Deadline));
        }
        if state.count >= self.maximum {
            return Err(error(BudgetErrorKind::Requests));
        }
        if role == RequestRole::Mutation && !self.operation.is_mutation() {
            return Err(error(BudgetErrorKind::UndeclaredMutation));
        }
        if role == RequestRole::Mutation && state.mutation {
            return Err(error(BudgetErrorKind::SecondMutation));
        }
        let grant = RequestGrant {
            sequence: state.count,
            context: ResponseContext {
                operation: self.operation,
                role,
                prior_mutation: state.mutation,
            },
        };
        state.count += 1;
        if role == RequestRole::Mutation {
            state.mutation = true
        }
        Ok(grant)
    }
}
