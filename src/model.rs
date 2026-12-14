use std::{collections::BTreeMap, time::Duration};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone)]
pub struct Limits {
    pub execution_time: Duration,
    pub recursion: usize,
    pub source_bytes: usize,
    pub result_bytes: usize,
    pub skill_bytes: usize,
    pub nodes: usize,
    pub routes: usize,
    pub suspensions: usize,
    pub value_depth: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            execution_time: Duration::from_secs(2),
            recursion: 64,
            source_bytes: 2 * 1024 * 1024,
            result_bytes: 10 * 1024 * 1024,
            skill_bytes: 64 * 1024 * 1024,
            nodes: 10_000,
            routes: 50_000,
            suspensions: 1000,
            value_depth: 128,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Agent {
    pub id: String,
    pub harness: String,
    pub instructions: String,
    pub skills: Vec<String>,
    pub source: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub metadata: serde_json::Value,
    pub source: String,
    pub files: BTreeMap<String, Vec<u8>>,
}

#[derive(Debug, Copy, Clone, Default, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Context {
    #[default]
    Proposal,
    Task,
}
#[derive(Debug, Copy, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SessionPolicy {
    #[default]
    Fresh,
    ReuseTask,
}
#[derive(Debug, Copy, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TerminalResult {
    Succeeded,
    Failed,
    Blocked,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Node {
    Issue {
        id: String,
        tracker: String,
        operation: crate::issues::Operation,
        #[serde(default)]
        target: Option<crate::issues::IssueTarget>,
        #[serde(default)]
        arguments: Option<serde_json::Map<String, serde_json::Value>>,
        #[serde(default)]
        request_file: Option<String>,
        #[serde(default)]
        result_file: Option<String>,
        #[serde(default)]
        context: Context,
    },
    Agent {
        id: String,
        agent: String,
        outcomes: Vec<String>,
        #[serde(default)]
        context: Context,
        #[serde(default)]
        session: SessionPolicy,
    },
    Command {
        id: String,
        argv: Vec<String>,
        #[serde(default)]
        context: Context,
    },
    Human {
        id: String,
        question: String,
        choices: BTreeMap<String, String>,
        #[serde(default)]
        context: Context,
    },
    Terminal {
        id: String,
        label: String,
        result: TerminalResult,
    },
    Fork {
        id: String,
        branches: Vec<String>,
        join: String,
    },
    Join {
        id: String,
        fork: String,
        next: String,
    },
}
impl Node {
    pub fn id(&self) -> &str {
        match self {
            Self::Issue { id, .. }
            | Self::Agent { id, .. }
            | Self::Command { id, .. }
            | Self::Human { id, .. }
            | Self::Terminal { id, .. }
            | Self::Fork { id, .. }
            | Self::Join { id, .. } => id,
        }
    }
    pub fn context(&self) -> Context {
        match self {
            Self::Issue { context, .. }
            | Self::Agent { context, .. }
            | Self::Command { context, .. }
            | Self::Human { context, .. } => *context,
            _ => Context::Proposal,
        }
    }
    pub fn outcomes(&self) -> Vec<&str> {
        match self {
            Self::Issue { operation, .. } => operation
                .outcomes()
                .into_iter()
                .map(crate::issues::Outcome::as_str)
                .collect(),
            Self::Agent { outcomes, .. } => outcomes.iter().map(String::as_str).collect(),
            Self::Command { .. } => vec!["exited_zero", "exited_nonzero", "launch_error"],
            Self::Human { choices, .. } => choices.keys().map(String::as_str).collect(),
            _ => vec![],
        }
    }
    pub fn executable(&self) -> bool {
        matches!(
            self,
            Self::Issue { .. } | Self::Agent { .. } | Self::Command { .. } | Self::Human { .. }
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Route {
    pub source: String,
    pub outcome: String,
    pub target: String,
    #[serde(default)]
    pub max_traversals: Option<u64>,
    #[serde(default)]
    pub limit_scope: Option<Context>,
    #[serde(default)]
    pub on_limit: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Workflow {
    pub id: String,
    pub entry: String,
    pub nodes: Vec<Node>,
    pub routes: Vec<Route>,
    #[serde(default)]
    pub max_runtime_seconds: Option<u64>,
    #[serde(default)]
    pub count_human_wait: bool,
    #[serde(default)]
    pub on_runtime_limit: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "crate::triggers::explicit_triggers"
    )]
    pub triggers: Vec<crate::triggers::StartingTrigger>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::triggers::explicit_backlog"
    )]
    pub backlog: Option<crate::triggers::Backlog>,
}
impl Workflow {
    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id() == id)
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SourcedWorkflow {
    pub source: String,
    pub graph: Workflow,
}

/// Immutable-by-ownership captured factory; no interpreter or live file handles.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedFactory {
    pub schema_version: u32,
    pub name: String,
    pub agents: BTreeMap<String, Agent>,
    pub skills: BTreeMap<String, Skill>,
    pub workflows: BTreeMap<String, SourcedWorkflow>,
    pub sources: BTreeMap<String, String>,
    pub declaration_api: String,
    pub interpreter_version: String,
    /// Version-2 nonsecret settings; absent from the version-1 wire representation.
    pub issue_trackers: BTreeMap<String, crate::issues::TrackerConnection>,
    pub trigger_defaults: crate::triggers::TriggerDefaults,
}
impl ResolvedFactory {
    pub fn canonical_bytes(&self) -> std::result::Result<Vec<u8>, serde_json::Error> {
        serde_json::to_vec(self)
    }
    pub fn fingerprint(&self) -> std::result::Result<String, serde_json::Error> {
        Ok(Sha256::digest(self.canonical_bytes()?)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect())
    }
}
