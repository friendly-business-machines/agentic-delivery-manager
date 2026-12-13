//! Pi 1.6.1 get_commands lists ALL resourceLoader skills (independent of the TUI
//! enableSkillCommands setting). Exact names and CLI/private paths are mandatory.
//! See tests/fixtures/pi/1.6.1/README.md for the inspected source provenance.
use crate::{
    adapters::{
        contracts::{self, Sha256Digest},
        scope::ScopeReference,
        skills::{MaterializedSkill, MaterializedSkills},
        transport::RpcPeer,
    },
    runner::records::Result,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    #[serde(rename = "type")]
    kind: String,
    id: String,
    command: String,
    success: bool,
    data: Data,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Data {
    commands: Vec<Command>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Command {
    name: String,
    #[serde(default)]
    description: Option<String>,
    source: String,
    #[serde(rename = "sourceInfo")]
    info: SourceInfo,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceInfo {
    path: PathBuf,
    source: String,
    scope: String,
    origin: String,
    #[serde(rename = "baseDir", default)]
    base: Option<PathBuf>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InventorySnapshot {
    selection: Sha256Digest,
    count: usize,
}
impl InventorySnapshot {
    pub fn selection(&self) -> &Sha256Digest {
        &self.selection
    }
    pub fn count(&self) -> usize {
        self.count
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedInventory {
    scope: ScopeReference,
    snapshot: InventorySnapshot,
}
impl VerifiedInventory {
    pub fn scope(&self) -> &ScopeReference {
        &self.scope
    }
    pub fn snapshot(&self) -> &InventorySnapshot {
        &self.snapshot
    }
}
fn validate(response: Response, expected: &[MaterializedSkill]) -> Result<InventorySnapshot> {
    if response.kind != "response"
        || response.id.is_empty()
        || response.command != "get_commands"
        || !response.success
    {
        return Err("Pi resource inventory command failed or has incompatible shape".into());
    }
    let mut wanted = BTreeMap::new();
    let mut paths = BTreeSet::new();
    for skill in expected {
        if !skill.skill_file.is_absolute()
            || wanted
                .insert(format!("skill:{}", skill.name), &skill.skill_file)
                .is_some()
            || !paths.insert(&skill.skill_file)
        {
            return Err("ambiguous expected Pi skill selection".into());
        }
    }
    if response.data.commands.len() != wanted.len() {
        return Err("Pi native command/skill inventory differs from frozen selection".into());
    }
    let mut names = BTreeSet::new();
    for command in response.data.commands {
        let _description = command.description; // Descriptive text is not authority.
        if !names.insert(command.name.clone())
            || command.source != "skill"
            || wanted.get(&command.name).copied() != Some(&command.info.path)
            || command.info.source != "cli"
            || command.info.scope != "temporary"
            || command.info.origin != "top-level"
            || command.info.base.is_some()
        {
            return Err(
                "Pi inventory contains duplicate, shadowed, ambient or unexpected resources".into(),
            );
        }
    }
    Ok(InventorySnapshot {
        selection: contracts::digest(&expected)?,
        count: expected.len(),
    })
}
/// Credential-free fixture/parser entry. Strict bytes reject duplicate JSON keys
/// before typed decoding; the native path below uses the bounded transport decoder.
pub fn validate_inventory_bytes(
    record: &[u8],
    expected: &[MaterializedSkill],
) -> Result<InventorySnapshot> {
    if record.len() > 1024 * 1024 {
        return Err("Pi resource inventory exceeds record bound".into());
    }
    let response =
        crate::run_store::decode(record).map_err(|_| "invalid Pi resource inventory record")?;
    validate(response, expected)
}
pub fn validate_inventory(
    record: Value,
    expected: &[MaterializedSkill],
) -> Result<InventorySnapshot> {
    let response =
        serde_json::from_value(record).map_err(|_| "invalid Pi resource inventory response")?;
    validate(response, expected)
}
/// Must complete before any workflow prompt. No original source is reread, no
/// skill is loaded by a script, and no native resource is silently filtered out.
/// The caller retains scope/process ownership and must stop on a failed check.
pub async fn verify_native_inventory(
    peer: &RpcPeer,
    materialized: &MaterializedSkills,
    names: &[String],
) -> Result<VerifiedInventory> {
    materialized.verify().await?;
    let expected = materialized.selection(names)?;
    let reply = peer
        .control(json!({"type":"get_commands"}))
        .await
        .map_err(|_| "Pi native resource inventory unavailable; do not prompt")?;
    let snapshot = validate_inventory(reply, &expected)?;
    materialized.verify().await?;
    Ok(VerifiedInventory {
        scope: peer.scope().clone(),
        snapshot,
    })
}
