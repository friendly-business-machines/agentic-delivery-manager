use crate::issues::{IssueQuery, IssueRef, NativeStatus, TrackerConnection};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Startup backlog policy, not an issue completion/ownership policy.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Backlog {
    #[default]
    Ignore,
    Include,
}
pub(crate) fn explicit_backlog<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Backlog>, D::Error> {
    Backlog::deserialize(deserializer).map(Some)
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TriggerDefaults {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "explicit_backlog"
    )]
    pub backlog: Option<Backlog>,
}
impl TriggerDefaults {
    pub fn is_empty(&self) -> bool {
        self.backlog.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Criteria {
    And { conditions: Vec<Criteria> },
    Or { conditions: Vec<Criteria> },
    Status { status: NativeStatus },
    Label { label: String },
    Assignee { assignee: String },
    Text { text: String },
    Parent { issue: IssueRef },
    MatchAll,
}
impl Criteria {
    /// Validate before any reader or planner traverses the expression.
    pub fn validate(&self, connection: &str) -> Result<(), String> {
        fn visit(
            value: &Criteria,
            connection: &str,
            depth: usize,
            remaining: &mut usize,
        ) -> Result<(), String> {
            if depth > 16 || *remaining == 0 {
                return Err("trigger criteria exceed depth/node limit".into());
            }
            *remaining -= 1;
            match value {
                Criteria::And { conditions } | Criteria::Or { conditions } => {
                    if conditions.is_empty() {
                        return Err("AND/OR criteria must not be empty".into());
                    }
                    for child in conditions {
                        visit(child, connection, depth + 1, remaining)?;
                    }
                    Ok(())
                }
                Criteria::Status { status } => status.validate(),
                Criteria::Label { label } => nonempty(label, "label"),
                Criteria::Assignee { assignee } => nonempty(assignee, "assignee"),
                Criteria::Text { text } => nonempty(text, "text"),
                Criteria::Parent { issue } => issue.validate_connection(connection),
                Criteria::MatchAll => Ok(()),
            }
        }
        visit(self, connection, 0, &mut 128)
    }
    /// One native leaf query. Boolean groups are evaluated by the read planner.
    pub fn query(&self) -> Result<IssueQuery, String> {
        let mut query = IssueQuery::default();
        match self {
            Self::Status { status } => query.statuses.push(status.clone()),
            Self::Label { label } => query.labels.push(label.clone()),
            Self::Assignee { assignee } => query.assignees.push(assignee.clone()),
            Self::Text { text } => query.text = Some(text.clone()),
            Self::Parent { issue } => query.parent = Some(issue.clone()),
            Self::MatchAll => (),
            _ => return Err("Boolean groups are not native leaf queries".into()),
        }
        Ok(query)
    }
}
fn yes() -> bool {
    true
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum StartingTrigger {
    Manual {
        id: String,
    },
    Issue {
        id: String,
        tracker: String,
        criteria: Criteria,
        #[serde(default = "yes")]
        reactivate_on_reentry: bool,
    },
}
impl StartingTrigger {
    pub fn id(&self) -> &str {
        match self {
            Self::Manual { id } | Self::Issue { id, .. } => id,
        }
    }
}
pub(crate) fn explicit_triggers<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<StartingTrigger>, D::Error> {
    let triggers = Vec::<StartingTrigger>::deserialize(deserializer)?;
    if triggers.is_empty() {
        return Err(serde::de::Error::custom(
            "explicit starting triggers must not be empty",
        ));
    }
    Ok(triggers)
}
fn nonempty(value: &str, field: &str) -> Result<(), String> {
    if value.trim().is_empty() || value.len() > 4096 {
        Err(format!("{field} must be nonempty and bounded"))
    } else {
        Ok(())
    }
}

pub fn validate_triggers(
    triggers: &[StartingTrigger],
    version: u32,
    backlog: Option<Backlog>,
    trackers: &BTreeMap<String, TrackerConnection>,
) -> Result<(), String> {
    if version < 3 {
        if !triggers.is_empty() || backlog.is_some() {
            return Err("starting triggers require schema_version = 3".into());
        }
        return Ok(());
    }
    if version != 3 || triggers.is_empty() || triggers.len() > 128 {
        return Err("version-3 workflow requires 1..128 explicit starting triggers".into());
    }
    let mut seen = BTreeSet::new();
    for trigger in triggers {
        nonempty(trigger.id(), "trigger ID")?;
        if !seen.insert(trigger.id()) {
            return Err(format!("duplicate trigger {}", trigger.id()));
        }
        if let StartingTrigger::Issue {
            tracker, criteria, ..
        } = trigger
        {
            let connection = trackers
                .get(tracker)
                .ok_or_else(|| format!("unknown trigger tracker {tracker}"))?;
            criteria.validate(tracker)?;
            fn parents(value: &Criteria, connection: &TrackerConnection) -> Result<(), String> {
                match value {
                    Criteria::And { conditions } | Criteria::Or { conditions } => {
                        for child in conditions {
                            parents(child, connection)?;
                        }
                    }
                    Criteria::Parent { issue }
                        if issue.provider != connection.provider()
                            || issue.scope != connection.scope()? =>
                    {
                        return Err(
                            "trigger parent reference does not match connection scope".into()
                        );
                    }
                    _ => (),
                }
                Ok(())
            }
            parents(criteria, connection)?;
        }
    }
    Ok(())
}

/// A manual invocation is only an available starting point when explicitly declared.
pub fn manual_trigger<'a>(
    factory: &'a crate::model::ResolvedFactory,
    workflow: &str,
    trigger: &str,
) -> Result<&'a StartingTrigger, String> {
    let graph = &factory
        .workflows
        .get(workflow)
        .ok_or("unknown workflow")?
        .graph;
    if factory.schema_version != 3 {
        return Err("declared manual invocation requires schema_version = 3".into());
    }
    graph
        .triggers
        .iter()
        .find(|t| matches!(t, StartingTrigger::Manual { id } if id == trigger))
        .ok_or_else(|| "manual starting trigger is not declared".into())
}

pub fn effective_backlog(
    factory: &crate::model::ResolvedFactory,
    workflow: &str,
) -> Result<Backlog, String> {
    let graph = &factory
        .workflows
        .get(workflow)
        .ok_or("unknown workflow")?
        .graph;
    Ok(graph
        .backlog
        .or(factory.trigger_defaults.backlog)
        .unwrap_or_default())
}
