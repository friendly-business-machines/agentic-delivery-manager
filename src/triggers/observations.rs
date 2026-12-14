//! Pure observed-match transitions. There is deliberately no execution-history input.
use super::{Backlog, discovery::issue_identity};
use crate::issues::IssueRef;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservationState {
    pub initialized: bool,
    pub revision: u64,
    pub matching: BTreeSet<IssueRef>,
    pub observed_matching: BTreeSet<IssueRef>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservationUpdate {
    pub prior_revision: u64,
    pub next: ObservationState,
    pub activate: Vec<IssueRef>,
}
impl ObservationState {
    pub fn validate(&self, maximum: usize) -> Result<(), String> {
        if self.observed_matching.len() > maximum
            || !self.matching.is_subset(&self.observed_matching)
            || (!self.initialized && (self.revision != 0 || !self.observed_matching.is_empty()))
            || (self.initialized && self.revision == 0)
        {
            return Err("invalid or over-limit trigger observation state".into());
        }
        for issue in &self.observed_matching {
            issue.validate()?;
            if issue_identity(issue) != *issue {
                return Err("observation identity contains unstable metadata".into());
            }
        }
        Ok(())
    }
    /// Call only with a complete, successful scan. Persist `next` and its accepted
    /// activations atomically. On any error, this state is unchanged.
    pub fn prepare(
        &self,
        matches: &BTreeSet<IssueRef>,
        backlog: Backlog,
        reactivate_on_reentry: bool,
        max_observations: usize,
        available_activations: usize,
    ) -> Result<ObservationUpdate, String> {
        self.validate(max_observations)?;
        if max_observations == 0 {
            return Err("observation limit must be positive".into());
        }
        let mut normalized = BTreeSet::new();
        for issue in matches {
            issue.validate()?;
            normalized.insert(issue_identity(issue));
        }
        let mut seen = self.observed_matching.clone();
        seen.extend(normalized.iter().cloned());
        if seen.len() > max_observations {
            return Err("trigger observation capacity exceeded".into());
        }
        let mut activate: Vec<_> = if !self.initialized {
            if backlog == Backlog::Include {
                normalized.iter().cloned().collect()
            } else {
                vec![]
            }
        } else {
            normalized
                .difference(&self.matching)
                .filter(|issue| reactivate_on_reentry || !self.observed_matching.contains(*issue))
                .cloned()
                .collect()
        };
        if !activate.is_empty() && available_activations == 0 {
            return Err("trigger pending capacity saturated; observation not consumed".into());
        }
        // Do not consume matches beyond admission capacity. A later complete
        // observation can admit them; they are not marked accepted or suppressed.
        for deferred in activate.iter().skip(available_activations) {
            normalized.remove(deferred);
        }
        activate.truncate(available_activations);
        seen = self.observed_matching.clone();
        seen.extend(normalized.iter().cloned());
        Ok(ObservationUpdate {
            prior_revision: self.revision,
            next: Self {
                initialized: true,
                revision: self
                    .revision
                    .checked_add(1)
                    .ok_or("observation revision exhausted")?,
                matching: normalized,
                observed_matching: seen,
            },
            activate,
        })
    }
}
