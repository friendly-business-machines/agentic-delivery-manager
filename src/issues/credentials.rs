//! Opt-in runtime credentials. Never constructed by factory loading or passed to harnesses.
use super::{ContractResult, IssueRequest, IssueResult};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialReference {
    name: String,
}
impl CredentialReference {
    pub fn environment(name: impl Into<String>) -> Result<Self, CredentialError> {
        let name = name.into();
        let mut chars = name.chars();
        if !chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            return Err(CredentialError {
                kind: CredentialErrorKind::InvalidReference,
                reference: None,
            });
        }
        Ok(Self { name })
    }
    pub fn name(&self) -> &str {
        &self.name
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialErrorKind {
    InvalidReference,
    Missing,
    InvalidValue,
    NotConfigured,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialError {
    pub kind: CredentialErrorKind,
    pub reference: Option<String>,
}
impl fmt::Display for CredentialError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "credential {:?}", self.kind)?;
        if let Some(reference) = &self.reference {
            write!(f, " ({reference})")?;
        }
        Ok(())
    }
}
impl std::error::Error for CredentialError {}

/// Intentionally not Clone, Serialize, or Deserialize. Debug/Display never reveal
/// the value. This is an in-memory transport secret, not a vault or memory sandbox.
///
/// ```compile_fail
/// use agentic_delivery_manager::issues::Secret;
/// let secret=Secret::new("not-a-persistable-value".into()).unwrap();
/// let _=serde_json::to_string(&secret);
/// ```
pub struct Secret(String);
impl Secret {
    pub fn new(value: String) -> Result<Self, CredentialError> {
        if value.trim().is_empty() || value.trim() != value || value.contains(['\0', '\r', '\n']) {
            return Err(CredentialError {
                kind: CredentialErrorKind::InvalidValue,
                reference: None,
            });
        }
        Ok(Self(value))
    }
    /// Explicit exposure is for an authenticated transport only; never persist or log it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}
impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret([REDACTED])")
    }
}
impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// A bounded, promptly returning reference lookup. Implementations must not run
/// tracker operations, setup commands, or unbounded/blocking remote discovery.
pub trait CredentialPort: Send + Sync {
    fn resolve(&self, reference: &CredentialReference) -> Result<Secret, CredentialError>;
}
/// The embedding must explicitly select this implementation. It reads only the
/// requested variable and never enumerates the environment or logs its value.
pub struct EnvironmentCredentials;
impl CredentialPort for EnvironmentCredentials {
    fn resolve(&self, reference: &CredentialReference) -> Result<Secret, CredentialError> {
        let value = match std::env::var(reference.name()) {
            Ok(value) => value,
            Err(std::env::VarError::NotPresent) => {
                return Err(CredentialError {
                    kind: CredentialErrorKind::Missing,
                    reference: Some(reference.name.clone()),
                });
            }
            Err(std::env::VarError::NotUnicode(_)) => {
                return Err(CredentialError {
                    kind: CredentialErrorKind::InvalidValue,
                    reference: Some(reference.name.clone()),
                });
            }
        };
        Secret::new(value).map_err(|_| CredentialError {
            kind: CredentialErrorKind::InvalidValue,
            reference: Some(reference.name.clone()),
        })
    }
}
/// A useful explicit default for an embedding that has not enabled credentials.
pub struct NoCredentials;
impl CredentialPort for NoCredentials {
    fn resolve(&self, reference: &CredentialReference) -> Result<Secret, CredentialError> {
        Err(CredentialError {
            kind: CredentialErrorKind::NotConfigured,
            reference: Some(reference.name.clone()),
        })
    }
}

/// Resolve only the frozen reference. The resolver never receives the destination
/// settings and cannot change their repository, project, or endpoint.
pub fn resolve_credentials(
    connection: &super::TrackerConnection,
    port: &dyn CredentialPort,
) -> Result<Option<Secret>, CredentialError> {
    let name = match connection {
        super::TrackerConnection::Github { credential_env, .. }
        | super::TrackerConnection::Linear { credential_env, .. }
        | super::TrackerConnection::Gitlab { credential_env, .. }
        | super::TrackerConnection::Gitea { credential_env, .. } => credential_env,
        super::TrackerConnection::BacklogMd { .. } | super::TrackerConnection::Beads { .. } => {
            return Ok(None);
        }
    };
    let reference = CredentialReference::environment(name)?;
    port.resolve(&reference)
        .map(Some)
        .map_err(|error| CredentialError {
            kind: error.kind,
            // Never trust an embedding's error to echo a value in its reference.
            reference: Some(reference.name().into()),
        })
}

/// Borrows only this call's resolved credentials, never the whole host environment.
pub struct CredentialRedactor<'a> {
    secrets: Vec<&'a Secret>,
}
impl<'a> CredentialRedactor<'a> {
    pub fn new(secrets: impl IntoIterator<Item = &'a Secret>) -> Self {
        let mut secrets: Vec<_> = secrets.into_iter().collect();
        secrets.sort_by_key(|secret| std::cmp::Reverse(secret.expose().len()));
        Self { secrets }
    }
    pub fn text(&self, input: &str) -> String {
        self.secrets.iter().fold(input.to_owned(), |text, secret| {
            text.replace(secret.expose(), "[REDACTED]")
        })
    }
    /// Requests must not be changed silently; reject rather than post a substituted body.
    pub fn check_request(&self, request: &IssueRequest) -> ContractResult<()> {
        fn check(value: &serde_json::Value, secrets: &[&Secret]) -> bool {
            match value {
                serde_json::Value::String(value) => {
                    secrets.iter().any(|s| value.contains(s.expose()))
                }
                serde_json::Value::Array(values) => values.iter().any(|v| check(v, secrets)),
                serde_json::Value::Object(values) => values.iter().any(|(k, v)| {
                    secrets.iter().any(|s| k.contains(s.expose())) || check(v, secrets)
                }),
                _ => false,
            }
        }
        if check(
            &serde_json::to_value(request).map_err(|_| "cannot inspect issue request")?,
            &self.secrets,
        ) {
            return Err(
                "request contains a resolved credential; refusing to persist or send it".into(),
            );
        }
        Ok(())
    }
    pub fn reason(&self, text: &str) -> ContractResult<SanitizedIssueReason> {
        let text = self.text(text);
        if text.trim().is_empty() || text.len() > 64 * 1024 || text.contains('\0') {
            return Err(
                "issue reason is blank, invalid, or exceeds the safe diagnostic bound".into(),
            );
        }
        Ok(SanitizedIssueReason(text))
    }
    pub fn resanitize(&self, safe: SanitizedIssueResult) -> ContractResult<SanitizedIssueResult> {
        let mut checked = self.result(safe.result())?;
        checked.redacted |= safe.redacted;
        Ok(checked)
    }
    pub fn result(&self, result: &IssueResult) -> ContractResult<SanitizedIssueResult> {
        fn scrub(
            value: &mut serde_json::Value,
            redactor: &CredentialRedactor<'_>,
            redacted: &mut bool,
        ) -> ContractResult<()> {
            match value {
                serde_json::Value::String(text) => {
                    let replacement = redactor.text(text);
                    *redacted |= replacement != *text;
                    *text = replacement;
                }
                serde_json::Value::Array(values) => {
                    for value in values {
                        scrub(value, redactor, redacted)?;
                    }
                }
                serde_json::Value::Object(values) => {
                    // Scrub keys too: provider data must not become a path for secret echoes.
                    let old = std::mem::take(values);
                    for (key, mut value) in old {
                        let safe = redactor.text(&key);
                        *redacted |= safe != key;
                        scrub(&mut value, redactor, redacted)?;
                        if values.insert(safe, value).is_some() {
                            return Err(
                                "redaction created ambiguous result keys; reconciliation required"
                                    .into(),
                            );
                        }
                    }
                }
                _ => {}
            }
            Ok(())
        }
        let mut value = serde_json::to_value(result).map_err(|_| "cannot sanitize issue result")?;
        let mut redacted = false;
        scrub(&mut value, self, &mut redacted)?;
        let result: IssueResult = serde_json::from_value(value).map_err(
            |_| "redaction made issue evidence structurally invalid; reconciliation required",
        )?;
        result
            .validate()
            .map_err(|_| "invalid sanitized issue evidence; reconciliation required")?;
        Ok(SanitizedIssueResult { result, redacted })
    }
}
impl fmt::Debug for CredentialRedactor<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CredentialRedactor")
            .field("count", &self.secrets.len())
            .finish()
    }
}

#[derive(Debug, Clone)]
pub struct SanitizedIssueReason(String);
impl SanitizedIssueReason {
    pub fn as_str(&self) -> &str {
        &self.0
    }
    pub fn into_string(self) -> String {
        self.0
    }
}

/// Sealed at the persistence boundary, rather than a raw provider response dump.
/// The caller must supply the actual resolved call credentials to the redactor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SanitizedIssueResult {
    result: IssueResult,
    redacted: bool,
}
impl SanitizedIssueResult {
    pub(crate) fn bound_diagnostic(mut self) -> Self {
        if let Some(error) = &mut self.result.error {
            if error.code.as_ref().is_some_and(|code| code.len() > 128) {
                error.code = None;
            }
            let max = (64usize * 1024).saturating_sub(error.code.as_ref().map_or(0, String::len));
            if error.message.len() > max {
                let mut end = max;
                while !error.message.is_char_boundary(end) {
                    end -= 1;
                }
                error.message.truncate(end);
            }
        }
        self
    }
    pub fn result(&self) -> &IssueResult {
        &self.result
    }
    pub fn redacted(&self) -> bool {
        self.redacted
    }
    pub fn into_result(self) -> IssueResult {
        self.result
    }
}
