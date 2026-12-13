//! Source-matched Pi RPC 1.6.1 profile. A profile declaration is not deployment
//! smoke certification. No helper in this module installs or prompts a harness.
use super::inventory::{VerifiedInventory, verify_native_inventory};
use crate::{
    adapters::{
        contracts::*,
        profiles::{AdapterProfile, Capabilities, Protocol},
        scope::SecretEnvironment,
        skills::MaterializedSkills,
        transport::RpcPeer,
    },
    runner::records::Result,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::{Component, Path, PathBuf},
    time::Duration,
};
pub const PROFILE_NAME: &str = "pi-rpc-1.6.1-v1";
pub const NATIVE_VERSION: &str = "1.6.1";
pub const OAUTH_LOW_PROFILE: &str = "pi-rpc-1.6.1-codex-oauth-low-v1";
pub fn managed_profile(name: &str) -> bool {
    matches!(name, PROFILE_NAME | OAUTH_LOW_PROFILE)
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Features {
    pub agent_settled: bool,
    pub resource_provenance: bool,
    pub explicit_sessions: bool,
    pub clear_queue: bool,
    pub abort_waits_idle: bool,
    pub abort_retry: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PiRpcProfile {
    pub version: u32,
    pub name: String,
    pub native_version: String,
    pub features: Features,
}
impl PiRpcProfile {
    pub fn baseline() -> Self {
        Self {
            version: 1,
            name: PROFILE_NAME.into(),
            native_version: NATIVE_VERSION.into(),
            features: Features {
                agent_settled: true,
                resource_provenance: true,
                explicit_sessions: true,
                clear_queue: true,
                abort_waits_idle: true,
                abort_retry: true,
            },
        }
    }
    pub fn oauth_low() -> Self {
        let mut profile = Self::baseline();
        profile.name = OAUTH_LOW_PROFILE.into();
        profile
    }
    pub fn for_launch(launch: &LaunchBinding) -> Result<Self> {
        let profile = if launch.profile == OAUTH_LOW_PROFILE {
            Self::oauth_low()
        } else {
            Self::baseline()
        };
        profile.validate()?;
        if launch.profile != profile.name {
            return Err("unsupported Pi launch profile".into());
        }
        Ok(profile)
    }
    pub fn validate(&self) -> Result<()> {
        if self.version != 1
            || !managed_profile(&self.name)
            || self.native_version != NATIVE_VERSION
            || !self.features.agent_settled
            || !self.features.resource_provenance
            || !self.features.explicit_sessions
            || !self.features.clear_queue
            || !self.features.abort_waits_idle
            || !self.features.abort_retry
        {
            return Err(
                "unsupported Pi version or missing settlement/resource/control features".into(),
            );
        }
        Ok(())
    }
    /// Check stdout of an explicitly scoped harmless version probe; no probe is
    /// performed by this parser. Startup/runtime code owns that child's lifecycle.
    pub fn check_version(&self, executable: &ExecutableBinding, output: &[u8]) -> Result<()> {
        self.validate()?;
        if executable.version != self.native_version
            || output.len() > 4096
            || std::str::from_utf8(output).ok().map(str::trim) != Some(NATIVE_VERSION)
        {
            return Err("Pi executable version differs from pinned native profile".into());
        }
        Ok(())
    }
    pub fn adapter_profile(&self) -> Result<AdapterProfile> {
        self.validate()?;
        Ok(AdapterProfile {
            version: 1,
            harness: "pi".into(),
            name: self.name.clone(),
            executable_version: self.native_version.clone(),
            protocol: Protocol::PiRpc,
            hosts: ["linux".into()].into(),
            capabilities: Capabilities {
                explicit_sessions: true,
                exact_skills: true,
                attributed_outcomes: true,
                inspection: true,
                cancellation: true,
                scoped_quiescence: true,
                task_reuse: true,
            },
        })
    }
    pub fn arguments(
        &self,
        launch: &LaunchBinding,
        layout: &PiLayout,
        native_session: &str,
        skills: &[PathBuf],
    ) -> Result<Vec<String>> {
        self.validate()?;
        launch.validate()?;
        layout.validate()?;
        validate_session_id(native_session)?;
        if launch.adapter != "pi"
            || launch.profile != self.name
            || launch.executable.version != self.native_version
            || launch.model.is_none()
            || launch.tools.iter().any(|tool| {
                !["read", "bash", "edit", "write", "grep", "find", "ls"].contains(&tool.as_str())
            })
        {
            return Err("Pi profile/model/tool selection is unsupported".into());
        }
        if self.name == OAUTH_LOW_PROFILE
            && (launch.model.as_ref().unwrap().provider != super::oauth::PROVIDER
                || !launch.tools.is_empty()
                || launch.credential_reference.is_none())
        {
            return Err(
                "subscription low profile requires explicit Codex credentials and no tools".into(),
            );
        }
        let mut args = vec![
            "--mode".into(),
            "rpc".into(),
            "--no-extensions".into(),
            "--no-mcp".into(),
            "--no-skills".into(),
            "--no-prompt-templates".into(),
            "--no-themes".into(),
            "--no-context-files".into(),
            "--no-approve".into(),
            "--offline".into(),
            "--session-id".into(),
            native_session.into(),
            "--session-dir".into(),
            text(&layout.sessions)?,
        ];
        let model = launch.model.as_ref().unwrap();
        args.extend([
            "--provider".into(),
            model.provider.clone(),
            "--model".into(),
            model.model.clone(),
        ]);
        if self.name == OAUTH_LOW_PROFILE {
            args.extend(["--thinking".into(), "low".into()]);
        }
        if launch.tools.is_empty() {
            args.push("--no-tools".into());
        } else {
            args.extend([
                "--tools".into(),
                launch.tools.iter().cloned().collect::<Vec<_>>().join(","),
            ]);
        }
        let mut unique = std::collections::BTreeSet::new();
        for skill in skills {
            if !skill.is_absolute()
                || !unique.insert(skill)
                || skill
                    .components()
                    .any(|c| matches!(c, Component::ParentDir))
            {
                return Err("invalid explicit Pi skill path".into());
            }
            args.extend(["--skill".into(), text(skill)?]);
        }
        Ok(args)
    }
    pub async fn handshake(
        &self,
        peer: &RpcPeer,
        expectation: &SessionExpectation,
        resources: &MaterializedSkills,
        names: &[String],
        deadline: Duration,
    ) -> Result<Handshake> {
        self.validate()?;
        expectation.validate()?;
        if deadline.is_zero() || tokio::time::Instant::now().checked_add(deadline).is_none() {
            return Err("invalid Pi setup deadline".into());
        }
        tokio::time::timeout(deadline, async {
            let state = read_state(peer).await?;
            state.require(expectation)?;
            self.require_thinking(&state)?;
            // Validate identities/initial idle BEFORE mutating even native controls.
            control(peer, "set_auto_retry", json!({"enabled":false})).await?;
            control(peer, "set_auto_compaction", json!({"enabled":false})).await?;
            control(peer, "abort_retry", json!({})).await?;
            let cleared = control(peer, "clear_queue", json!({})).await?;
            let queue: Queue =
                serde_json::from_value(cleared.ok_or("Pi queue control lacks data")?)
                    .map_err(|_| "Pi queue control incompatible")?;
            if !queue.steering.is_empty() || !queue.follow_up.is_empty() {
                return Err("unexpected native queued work at setup".into());
            }
            control(peer, "abort", json!({})).await?;
            let inventory = verify_native_inventory(peer, resources, names).await?;
            let state = read_state(peer).await?;
            state.require(expectation)?;
            self.require_thinking(&state)?;
            if state.auto_compaction_enabled {
                return Err("Pi failed to disable automatic compaction".into());
            }
            Ok(Handshake { state, inventory })
        })
        .await
        .map_err(|_| "Pi native setup deadline; do not prompt")?
    }
}
impl PiRpcProfile {
    fn require_thinking(&self, state: &State) -> Result<()> {
        if self.name == OAUTH_LOW_PROFILE
            && (state.thinking_level != "low"
                || state.model.get("maxTokens").and_then(Value::as_u64) != Some(512))
        {
            return Err(
                "Pi did not honor required low thinking/output policy; do not prompt".into(),
            );
        }
        Ok(())
    }
}
pub(crate) fn managed_models(launch: &LaunchBinding) -> Option<Value> {
    if launch.profile != OAUTH_LOW_PROFILE {
        return None;
    }
    let model = launch.model.as_ref()?;
    Some(
        json!({"providers":{"openai-codex":{"modelOverrides":{model.model.clone():{"maxTokens":512}}}}}),
    )
}
fn text(path: &Path) -> Result<String> {
    path.to_str()
        .filter(|p| !p.contains('\0'))
        .map(str::to_owned)
        .ok_or_else(|| "Pi path is not representable".into())
}
pub fn validate_session_id(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        || !id.as_bytes()[0].is_ascii_alphanumeric()
        || !id.as_bytes()[id.len() - 1].is_ascii_alphanumeric()
    {
        return Err("invalid owned Pi session identity".into());
    }
    Ok(())
}
#[derive(Debug, Clone)]
pub struct PiLayout {
    pub root: PathBuf,
    pub agent: PathBuf,
    pub sessions: PathBuf,
    pub home: PathBuf,
}
impl PiLayout {
    pub fn validate(&self) -> Result<()> {
        let paths = [&self.root, &self.agent, &self.sessions, &self.home];
        if paths.iter().any(|p| {
            !p.is_absolute()
                || p.to_str().is_none_or(|s| s.contains('\0'))
                || p.components().any(|c| matches!(c, Component::ParentDir))
        }) {
            return Err("invalid absolute owned Pi layout".into());
        }
        let children = [&self.agent, &self.sessions, &self.home];
        if children
            .iter()
            .any(|p| !p.starts_with(&self.root) || *p == &self.root)
            || children.iter().enumerate().any(|(i, p)| {
                children
                    .iter()
                    .enumerate()
                    .any(|(j, q)| i != j && p.starts_with(q))
            })
        {
            return Err("Pi layout directories must be distinct contained children".into());
        }
        Ok(())
    }
    pub fn environment(&self, base: SecretEnvironment) -> Result<SecretEnvironment> {
        self.validate()?;
        let mut values = base.into_values();
        if values
            .keys()
            .any(|key| crate::adapters::environment::customization(key))
        {
            return Err("unapproved Pi executable/configuration customization".into());
        }
        for (key, value) in [
            ("PI_CODING_AGENT_DIR", text(&self.agent)?),
            ("PI_CODING_AGENT_SESSION_DIR", text(&self.sessions)?),
            ("HOME", text(&self.home)?),
            ("XDG_CONFIG_HOME", text(&self.home.join("config"))?),
            ("PI_OFFLINE", "1".into()),
            ("PI_SKIP_VERSION_CHECK", "1".into()),
            ("PI_TELEMETRY", "0".into()),
        ] {
            values.insert(key.into(), value);
        }
        SecretEnvironment::new(values)
    }
}
/// Must be exclusively materialized/verified in the private agent directory by
/// session preparation. Cache warming defaults to idle in 1.6.1, so disable it.
pub fn managed_settings() -> Value {
    json!({"defaultProjectTrust":"never","packages":[],"extensions":[],"skills":[],"prompts":[],"themes":[],"enableSkillCommands":true,"cacheWarming":"off","compaction":{"enabled":false},"retry":{"enabled":false,"maxRetries":0,"provider":{"maxRetries":0}},"enableInstallTelemetry":false,"enableAnalytics":false})
}
#[derive(Debug, Clone)]
pub struct SessionExpectation {
    pub id: String,
    pub directory: PathBuf,
    pub file: Option<PathBuf>,
    pub model: ModelBinding,
}
impl SessionExpectation {
    pub(crate) fn validate(&self) -> Result<()> {
        validate_session_id(&self.id)?;
        if !self.directory.is_absolute()
            || self
                .directory
                .to_str()
                .is_none_or(|path| path.contains('\0'))
            || [&self.model.provider, &self.model.model]
                .iter()
                .any(|value| value.trim().is_empty() || value.contains('\0'))
            || self
                .directory
                .components()
                .any(|p| matches!(p, Component::ParentDir))
            || self
                .file
                .as_ref()
                .is_some_and(|p| !contained_session_file(p, &self.directory))
        {
            return Err("invalid owned Pi session path expectation".into());
        }
        Ok(())
    }
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct State {
    pub model: Value,
    pub thinking_level: String,
    pub is_streaming: bool,
    pub is_compacting: bool,
    pub steering_mode: String,
    pub follow_up_mode: String,
    pub session_file: PathBuf,
    pub session_id: String,
    #[serde(default)]
    pub session_name: Option<String>,
    pub auto_compaction_enabled: bool,
    pub message_count: u64,
    pub pending_message_count: u64,
}
impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PiState([private session/model data])")
    }
}
fn contained_session_file(path: &Path, directory: &Path) -> bool {
    path.is_absolute()
        && path.parent() == Some(directory)
        && path.extension().and_then(|ext| ext.to_str()) == Some("jsonl")
        && path.to_str().is_some_and(|p| !p.contains('\0'))
        && !path.components().any(|p| matches!(p, Component::ParentDir))
}
impl State {
    pub fn require_identity(&self, expected: &SessionExpectation) -> Result<()> {
        expected.validate()?;
        if self.session_id != expected.id
            || !contained_session_file(&self.session_file, &expected.directory)
            || expected
                .file
                .as_ref()
                .is_some_and(|p| p != &self.session_file)
            || self.model.get("provider").and_then(Value::as_str)
                != Some(expected.model.provider.as_str())
            || self.model.get("id").and_then(Value::as_str) != Some(expected.model.model.as_str())
        {
            return Err("Pi native session/model/path differs from owned binding".into());
        }
        Ok(())
    }
    pub fn require(&self, expected: &SessionExpectation) -> Result<()> {
        self.require_identity(expected)?;
        if self.is_streaming || self.is_compacting || self.pending_message_count != 0 {
            return Err("Pi session is not initially idle; do not submit another prompt".into());
        }
        Ok(())
    }
}
#[derive(Debug)]
pub struct Handshake {
    pub state: State,
    pub inventory: VerifiedInventory,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Queue {
    steering: Vec<String>,
    #[serde(rename = "followUp")]
    follow_up: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    #[serde(rename = "type")]
    kind: String,
    id: String,
    command: String,
    success: bool,
    #[serde(default)]
    data: Option<Value>,
    #[serde(default)]
    error: Option<String>,
}
pub async fn control(peer: &RpcPeer, command: &str, extra: Value) -> Result<Option<Value>> {
    control_lane(
        peer,
        command,
        extra,
        matches!(
            command,
            "abort" | "abort_retry" | "clear_queue" | "set_auto_retry" | "set_auto_compaction"
        ),
    )
    .await
}
async fn control_lane(
    peer: &RpcPeer,
    command: &str,
    extra: Value,
    stopping: bool,
) -> Result<Option<Value>> {
    let mut payload = extra
        .as_object()
        .cloned()
        .ok_or("Pi control data must be an object")?;
    payload.insert("type".into(), json!(command));
    let raw = if stopping {
        peer.control(Value::Object(payload)).await
    } else {
        peer.request(Value::Object(payload)).await
    }
    .map_err(|_| "Pi native control failed; state may be uncertain")?;
    let reply: Reply =
        serde_json::from_value(raw).map_err(|_| "incompatible Pi control response")?;
    if reply.kind != "response"
        || reply.id.is_empty()
        || reply.command != command
        || !reply.success
        || reply.error.is_some()
    {
        return Err("Pi native control unsupported or failed".into());
    }
    Ok(reply.data)
}
pub(crate) async fn clear_queue(peer: &RpcPeer) -> Result<()> {
    let _: Queue = serde_json::from_value(
        control(peer, "clear_queue", json!({}))
            .await?
            .ok_or("Pi queue control lacks data")?,
    )
    .map_err(|_| "incompatible Pi queue control")?;
    Ok(())
}
/// Reserved stop capacity also covers the final idle probe, so ordinary stalled
/// inspectors cannot starve cancellation acknowledgement.
pub(crate) async fn stopping_state(peer: &RpcPeer) -> Result<State> {
    serde_json::from_value(
        control_lane(peer, "get_state", json!({}), true)
            .await?
            .ok_or("Pi stopping state lacks data")?,
    )
    .map_err(|_| "incompatible Pi stopping state".to_owned())
}
pub async fn read_state(peer: &RpcPeer) -> Result<State> {
    let data = control(peer, "get_state", json!({}))
        .await?
        .ok_or("Pi state response has no data")?;
    serde_json::from_value(data)
        .map_err(|_| "Pi state lacks required session/control features".into())
}
