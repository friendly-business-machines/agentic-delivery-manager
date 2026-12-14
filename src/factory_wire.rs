//! Explicit factory wire-version dispatch. In particular, adding fields to the
//! owned model must never add default fields to a saved version-1 fingerprint.
use crate::{issues::TrackerConnection, model::*};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error, ser::SerializeStruct};
use std::collections::BTreeMap;

impl Serialize for ResolvedFactory {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.schema_version < 3
            && (!self.trigger_defaults.is_empty()
                || self
                    .workflows
                    .values()
                    .any(|w| !w.graph.triggers.is_empty() || w.graph.backlog.is_some()))
        {
            return Err(serde::ser::Error::custom(
                "starting triggers require factory version 3",
            ));
        }
        let fields = match self.schema_version {
            1 if self.issue_trackers.is_empty() && !has_issues(&self.workflows) => 8,
            1 => {
                return Err(serde::ser::Error::custom(
                    "version 1 cannot contain issue nodes or tracker connections",
                ));
            }
            2 => 9,
            3 => 10,
            _ => return Err(serde::ser::Error::custom("unsupported factory version")),
        };
        // Preserve the original field order exactly. This is a content fingerprint,
        // not just an equivalent JSON object whose keys may be reordered freely.
        let mut wire = serializer.serialize_struct("ResolvedFactory", fields)?;
        wire.serialize_field("schema_version", &self.schema_version)?;
        wire.serialize_field("name", &self.name)?;
        wire.serialize_field("agents", &self.agents)?;
        wire.serialize_field("skills", &self.skills)?;
        wire.serialize_field("workflows", &self.workflows)?;
        wire.serialize_field("sources", &self.sources)?;
        wire.serialize_field("declaration_api", &self.declaration_api)?;
        wire.serialize_field("interpreter_version", &self.interpreter_version)?;
        if self.schema_version >= 2 {
            wire.serialize_field("issue_trackers", &self.issue_trackers)?;
        }
        if self.schema_version == 3 {
            wire.serialize_field("trigger_defaults", &self.trigger_defaults)?;
        }
        wire.end()
    }
}

fn has_issues(workflows: &BTreeMap<String, SourcedWorkflow>) -> bool {
    workflows.values().any(|w| {
        w.graph
            .nodes
            .iter()
            .any(|n| matches!(n, Node::Issue { .. }))
    })
}

fn present_trackers<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<BTreeMap<String, TrackerConnection>>, D::Error> {
    // Distinguish an absent legacy field from a present field, including null.
    BTreeMap::deserialize(deserializer).map(Some)
}
fn present_defaults<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<crate::triggers::TriggerDefaults>, D::Error> {
    crate::triggers::TriggerDefaults::deserialize(deserializer).map(Some)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FactoryWire {
    schema_version: u32,
    name: String,
    agents: BTreeMap<String, Agent>,
    skills: BTreeMap<String, Skill>,
    workflows: BTreeMap<String, SourcedWorkflow>,
    sources: BTreeMap<String, String>,
    declaration_api: String,
    interpreter_version: String,
    #[serde(default, deserialize_with = "present_trackers")]
    issue_trackers: Option<BTreeMap<String, TrackerConnection>>,
    #[serde(default, deserialize_with = "present_defaults")]
    trigger_defaults: Option<crate::triggers::TriggerDefaults>,
}
impl<'de> Deserialize<'de> for ResolvedFactory {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = FactoryWire::deserialize(deserializer)?;
        if wire.schema_version == 1 && has_issues(&wire.workflows) {
            return Err(D::Error::custom(
                "issue operations require factory version 2",
            ));
        }
        let issue_trackers = match (wire.schema_version, wire.issue_trackers) {
            (1, None) => BTreeMap::new(),
            (1, Some(_)) => {
                return Err(D::Error::custom(
                    "version 1 cannot contain tracker connections",
                ));
            }
            (2 | 3, Some(trackers)) => trackers,
            (2 | 3, None) => {
                return Err(D::Error::custom(
                    "version 2 requires issue_trackers in its frozen wire representation",
                ));
            }
            _ => return Err(D::Error::custom("unsupported factory version")),
        };
        let trigger_defaults = match (wire.schema_version, wire.trigger_defaults) {
            (1 | 2, None) => crate::triggers::TriggerDefaults::default(),
            (3, Some(value)) => value,
            _ => {
                return Err(D::Error::custom(
                    "trigger defaults must be present only in version 3",
                ));
            }
        };
        for sourced in wire.workflows.values() {
            crate::triggers::validate_triggers(
                &sourced.graph.triggers,
                wire.schema_version,
                sourced.graph.backlog,
                &issue_trackers,
            )
            .map_err(D::Error::custom)?;
        }
        Ok(Self {
            schema_version: wire.schema_version,
            name: wire.name,
            agents: wire.agents,
            skills: wire.skills,
            workflows: wire.workflows,
            sources: wire.sources,
            declaration_api: wire.declaration_api,
            interpreter_version: wire.interpreter_version,
            issue_trackers,
            trigger_defaults,
        })
    }
}
