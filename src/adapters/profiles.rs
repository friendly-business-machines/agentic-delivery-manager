//! Explicit support registration, never executable discovery or a harness enum
//! imposed on factory validation. Research inventory entries are pending targets.
use super::{contracts::LaunchBinding, scope::ExecutionScope};
use crate::runner::{ports::ExecutionPort, records::Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    PiRpc,
    CodexAppServer,
    Acp,
    Http,
    NativeJson,
    Custom(String),
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capabilities {
    pub explicit_sessions: bool,
    pub exact_skills: bool,
    pub attributed_outcomes: bool,
    pub inspection: bool,
    pub cancellation: bool,
    pub scoped_quiescence: bool,
    pub task_reuse: bool,
}
impl Capabilities {
    pub(crate) fn require(&self, reuse: bool) -> Result<()> {
        if !self.explicit_sessions
            || !self.exact_skills
            || !self.attributed_outcomes
            || !self.inspection
            || !self.cancellation
            || !self.scoped_quiescence
            || (reuse && !self.task_reuse)
        {
            return Err("adapter lacks required execution capabilities".into());
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdapterProfile {
    pub version: u32,
    pub harness: String,
    pub name: String,
    pub executable_version: String,
    pub protocol: Protocol,
    pub hosts: BTreeSet<String>,
    pub capabilities: Capabilities,
}
impl AdapterProfile {
    pub fn validate(&self) -> Result<()> {
        if self.version != 1
            || [&self.harness, &self.name, &self.executable_version]
                .iter()
                .any(|s| s.trim().is_empty() || s.contains('\0'))
            || self.hosts.is_empty()
            || self.hosts.iter().any(|s| s.trim().is_empty())
        {
            return Err("invalid adapter support profile".into());
        }
        Ok(())
    }
    pub fn require(&self, launch: &LaunchBinding, host: &str, reuse: bool) -> Result<()> {
        self.validate()?;
        launch.validate()?;
        if self.harness != launch.adapter
            || self.name != launch.profile
            || (launch.adapter != "command" && self.executable_version != launch.executable.version)
            || !self.hosts.contains(host)
        {
            return Err("unsupported adapter host, executable version or protocol profile".into());
        }
        if launch.adapter == "command" {
            if !self.capabilities.inspection
                || !self.capabilities.cancellation
                || !self.capabilities.scoped_quiescence
            {
                return Err("command adapter lacks lifecycle capabilities".into());
            }
            Ok(())
        } else {
            self.capabilities.require(reuse)
        }
    }
}
/// Registration requires a concrete implementation, not merely a launch command.
/// The caller is trusted to supply truthful, conformance-tested profile metadata.
pub trait LiveDriver: ExecutionPort {
    /// Nonblocking/non-reentrant handoff of a verified durable journal record.
    /// Native constructors must bind this record, not hash captured resources or
    /// perform I/O. This is required, not a legacy key-only/default path.
    fn bind_prepared(&self, record: super::ledger::OperationRecord) -> Result<()>;
}
impl LiveDriver for crate::runner::fakes::FakeExecutor {
    fn bind_prepared(&self, record: super::ledger::OperationRecord) -> Result<()> {
        if record.binding.epoch() == 0 {
            Err("invalid fake prepared epoch".into())
        } else {
            Ok(())
        }
    }
}
struct Registration {
    profile: AdapterProfile,
    driver: Arc<dyn LiveDriver>,
}
#[derive(Default)]
pub struct AdapterRegistry {
    registrations: BTreeMap<String, Registration>,
}
impl AdapterRegistry {
    pub fn register(&mut self, profile: AdapterProfile, driver: Arc<dyn LiveDriver>) -> Result<()> {
        profile.validate()?;
        if self.registrations.contains_key(&profile.harness) {
            return Err("adapter already registered".into());
        }
        self.registrations
            .insert(profile.harness.clone(), Registration { profile, driver });
        Ok(())
    }
    /// Pure capability checking; does not start/probe processes or resolve credentials.
    pub fn require(
        &self,
        launch: &LaunchBinding,
        host: &str,
        reuse: bool,
        scope: Option<&dyn ExecutionScope>,
    ) -> Result<&AdapterProfile> {
        let entry = self
            .registrations
            .get(&launch.adapter)
            .ok_or_else(|| format!("adapter unavailable: {}", launch.adapter))?;
        entry.profile.require(launch, host, reuse)?;
        let scope = scope.ok_or("execution-scope provider required")?;
        scope.profile().require(&launch.scope_profile, host)?;
        Ok(&entry.profile)
    }
    pub fn driver(&self, harness: &str) -> Result<Arc<dyn LiveDriver>> {
        self.registrations
            .get(harness)
            .map(|e| e.driver.clone())
            .ok_or_else(|| format!("adapter unavailable: {harness}"))
    }
    /// Installed implementations only. This intentionally excludes the research catalog.
    pub fn profiles(&self) -> impl Iterator<Item = &AdapterProfile> {
        self.registrations.values().map(|e| &e.profile)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResearchTarget {
    pub id: &'static str,
    pub name: &'static str,
    pub source: &'static str,
}
/// None of these entries registers a driver or certifies a deployment profile.
pub const REQUESTED_TARGETS: [ResearchTarget; 10] = [
    ResearchTarget {
        id: "pi",
        name: "Pi",
        source: "https://github.com/earendil-works/pi",
    },
    ResearchTarget {
        id: "claude-code",
        name: "Claude Code",
        source: "https://code.claude.com/docs/en/headless",
    },
    ResearchTarget {
        id: "codex",
        name: "Codex",
        source: "https://learn.chatgpt.com/docs/app-server",
    },
    ResearchTarget {
        id: "github-copilot",
        name: "GitHub Copilot CLI",
        source: "https://docs.github.com/en/copilot/reference/copilot-cli-reference/acp-server",
    },
    ResearchTarget {
        id: "opencode",
        name: "OpenCode",
        source: "https://opencode.ai/docs/server/",
    },
    ResearchTarget {
        id: "antigravity",
        name: "Google Antigravity CLI",
        source: "https://antigravity.google/product/antigravity-cli/",
    },
    ResearchTarget {
        id: "grok-build",
        name: "Grok Build (formerly Cursor CLI)",
        source: "https://cursor.com/cli",
    },
    ResearchTarget {
        id: "kimi-code",
        name: "Kimi Code",
        source: "https://www.kimi.com/code/docs/en/kimi-code-cli/reference/kimi-acp",
    },
    ResearchTarget {
        id: "qwen-code",
        name: "Qwen Code",
        source: "https://qwenlm.github.io/qwen-code-docs/en/developers/sdk-typescript/",
    },
    ResearchTarget {
        id: "deepseek-harness",
        name: "DeepSeek Harness",
        source: "https://www.deepseek.com/en/harness/",
    },
];
