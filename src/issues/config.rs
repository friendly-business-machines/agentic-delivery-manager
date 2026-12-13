//! Nonsecret version-2 connection wire settings. No credentials or clients are resolved here.
use super::{ContractResult, Provider};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinearAuthentication {
    ApiKey,
    Bearer,
}

/// Named in the manifest; captured in the factory. Inline secrets, arbitrary headers,
/// and executable command templates are deliberately not configuration fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "provider", rename_all = "snake_case", deny_unknown_fields)]
pub enum TrackerConnection {
    BacklogMd {
        root: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        executable: Option<String>,
    },
    Beads {
        root: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        executable: Option<String>,
    },
    Github {
        api_base: String,
        repository: String,
        credential_env: String,
    },
    Linear {
        api_base: String,
        team: String,
        authentication: LinearAuthentication,
        credential_env: String,
    },
    Gitlab {
        api_base: String,
        project: String,
        credential_env: String,
    },
    Gitea {
        api_base: String,
        repository: String,
        credential_env: String,
    },
}
pub fn validate_connection_name(name: &str) -> ContractResult<()> {
    let mut chars = name.chars();
    if !chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err("connection name must start with a letter or underscore and contain only ASCII letters, digits, underscores, or hyphens".into());
    }
    Ok(())
}
fn segment(value: &str) -> bool {
    !value.is_empty()
        && value != "."
        && value != ".."
        && value
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
}
fn repository(value: &str) -> ContractResult<()> {
    let parts: Vec<_> = value.split('/').collect();
    if parts.len() != 2 || !parts.into_iter().all(segment) {
        return Err("repository must be an unambiguous owner/name pair".into());
    }
    Ok(())
}
fn api_base(value: &str) -> ContractResult<()> {
    let parsed = url::Url::parse(value).map_err(|_| "api_base must be an absolute HTTPS URL")?;
    if parsed.scheme() != "https"
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || value.chars().any(char::is_whitespace)
        || value.chars().any(char::is_control)
        || value.contains('\\')
    {
        return Err("api_base must use HTTPS without embedded credentials, query, fragment, or unsafe characters".into());
    }
    Ok(())
}
fn credential_reference(value: &str) -> ContractResult<()> {
    let mut chars = value.chars();
    if !chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(
            "credential_env must name an environment variable, not contain a credential value"
                .into(),
        );
    }
    Ok(())
}
fn local(root: &str, executable: &Option<String>) -> ContractResult<()> {
    if root.trim().is_empty()
        || root.contains(['\\', ':', '\0', '{', '}'])
        || root.chars().any(char::is_control)
        || std::path::Path::new(root).is_absolute()
        || root.split('/').any(|p| p == "..")
    {
        return Err("local root must be a contained project-relative path without traversal or substitutions".into());
    }
    if let Some(executable) = executable
        && (executable.trim().is_empty()
            || executable.starts_with('-')
            || executable.chars().any(char::is_control))
    {
        return Err("executable must name a nonempty program path, not command arguments".into());
    }
    // Only declarations are checked here: do not stat a tracker store or require a tool.
    Ok(())
}
impl TrackerConnection {
    pub fn validate(&self) -> ContractResult<()> {
        match self {
            Self::BacklogMd { root, executable } | Self::Beads { root, executable } => {
                local(root, executable)
            }
            Self::Github {
                api_base: base,
                repository: repo,
                credential_env,
            }
            | Self::Gitea {
                api_base: base,
                repository: repo,
                credential_env,
            } => {
                api_base(base)?;
                repository(repo)?;
                credential_reference(credential_env)
            }
            Self::Linear {
                api_base: base,
                team,
                credential_env,
                ..
            } => {
                api_base(base)?;
                credential_reference(credential_env)?;
                if team.len() != 36
                    || !team.bytes().enumerate().all(|(i, b)| {
                        if matches!(i, 8 | 13 | 18 | 23) {
                            b == b'-'
                        } else {
                            b.is_ascii_hexdigit()
                        }
                    })
                {
                    return Err("Linear team must be its native UUID".into());
                }
                Ok(())
            }
            Self::Gitlab {
                api_base: base,
                project,
                credential_env,
            } => {
                api_base(base)?;
                credential_reference(credential_env)?;
                let numeric = !project.is_empty()
                    && project.bytes().all(|b| b.is_ascii_digit())
                    && project.parse::<u64>().is_ok_and(|v| v > 0);
                let parts: Vec<_> = project.split('/').collect();
                if !(numeric || parts.len() >= 2 && parts.into_iter().all(segment)) {
                    return Err("GitLab project must be a positive numeric ID or unambiguous namespaced path".into());
                }
                Ok(())
            }
        }
    }
    pub fn scope(&self) -> ContractResult<super::IssueScope> {
        self.validate()?;
        Ok(match self {
            Self::BacklogMd { root, .. } | Self::Beads { root, .. } => {
                super::IssueScope::LocalProject { root: root.clone() }
            }
            Self::Github { repository, .. } | Self::Gitea { repository, .. } => {
                let (owner, repository) = repository.split_once('/').expect("validated repository");
                super::IssueScope::Repository {
                    owner: owner.into(),
                    repository: repository.into(),
                }
            }
            Self::Linear { team, .. } => super::IssueScope::LinearTeam { team: team.clone() },
            Self::Gitlab { project, .. } => super::IssueScope::GitlabProject {
                project: project.clone(),
            },
        })
    }
    pub fn provider(&self) -> Provider {
        match self {
            Self::BacklogMd { .. } => Provider::BacklogMd,
            Self::Beads { .. } => Provider::Beads,
            Self::Github { .. } => Provider::Github,
            Self::Linear { .. } => Provider::Linear,
            Self::Gitlab { .. } => Provider::Gitlab,
            Self::Gitea { .. } => Provider::Gitea,
        }
    }
}
