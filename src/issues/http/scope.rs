use super::*;
use crate::issues::{LinearAuthentication, TrackerConnection, validate_connection_name};
use sha2::{Digest, Sha256};
use url::Url;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpAuthentication {
    Bearer,
    Token,
    PrivateToken,
    ApiKey,
}
#[derive(Clone)]
pub struct HttpScope {
    base: Url,
    path: String,
    fingerprint: String,
    authentication: HttpAuthentication,
}
#[derive(Clone)]
pub struct HttpTarget {
    url: Url,
    fingerprint: String,
}
impl fmt::Debug for HttpTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpTarget")
            .field("scope", &self.fingerprint)
            .finish_non_exhaustive()
    }
}
impl HttpTarget {
    pub fn as_str(&self) -> &str {
        self.url.as_str()
    }
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }
    pub(crate) fn url(&self) -> &Url {
        &self.url
    }
}
impl HttpScope {
    pub fn from_connection(name: &str, connection: &TrackerConnection) -> HttpResult<Self> {
        validate_connection_name(name)
            .and_then(|_| connection.validate())
            .map_err(|_| HttpError::not_sent(HttpErrorKind::Configuration))?;
        let (base, authentication) = match connection {
            TrackerConnection::Github { api_base, .. } => (api_base, HttpAuthentication::Bearer),
            TrackerConnection::Linear {
                api_base,
                authentication,
                ..
            } => (
                api_base,
                if *authentication == LinearAuthentication::ApiKey {
                    HttpAuthentication::ApiKey
                } else {
                    HttpAuthentication::Bearer
                },
            ),
            TrackerConnection::Gitlab { api_base, .. } => {
                (api_base, HttpAuthentication::PrivateToken)
            }
            TrackerConnection::Gitea { api_base, .. } => (api_base, HttpAuthentication::Token),
            _ => return Err(HttpError::not_sent(HttpErrorKind::Configuration)),
        };
        raw_url_check(base)?;
        let base =
            Url::parse(base).map_err(|_| HttpError::not_sent(HttpErrorKind::Configuration))?;
        let path = decoded_path(base.path())?.trim_end_matches('/').to_owned();
        let bytes = serde_json::to_vec(&(name, connection))
            .map_err(|_| HttpError::not_sent(HttpErrorKind::Configuration))?;
        let fingerprint = Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Ok(Self {
            base,
            path,
            fingerprint,
            authentication,
        })
    }
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }
    pub fn credentials<'a>(&self, secret: &'a Secret) -> HttpCredentials<'a> {
        HttpCredentials {
            fingerprint: self.fingerprint.clone(),
            authentication: self.authentication,
            secret,
        }
    }
    /// Append data segments, never a raw URL path or authority. Embedded slashes
    /// (e.g. GitLab project paths) are encoded; traversal is refused even when encoded.
    pub fn endpoint(
        &self,
        segments: &[&str],
        query: &[(String, String)],
    ) -> HttpResult<HttpTarget> {
        let mut url = self.base.clone();
        if !segments.is_empty() {
            let mut path = url
                .path_segments_mut()
                .map_err(|_| HttpError::not_sent(HttpErrorKind::Destination))?;
            path.pop_if_empty();
            for segment in segments {
                if segment.is_empty() {
                    return Err(HttpError::not_sent(HttpErrorKind::Destination));
                }
                decoded_path(segment)?;
                path.push(segment);
            }
        }
        if !query.is_empty() {
            url.query_pairs_mut()
                .extend_pairs(query.iter().map(|(k, v)| (k, v)));
        }
        let target = HttpTarget {
            url,
            fingerprint: self.fingerprint.clone(),
        };
        self.check(&target)?;
        Ok(target)
    }
    /// Resolve authenticated next-page links only inside the frozen API base.
    /// This is validation, not permission to iterate pages automatically.
    pub fn pagination_link(&self, current: &HttpTarget, link: &str) -> HttpResult<HttpTarget> {
        self.check(current)?;
        raw_url_check(link)?;
        if link.starts_with("//") {
            return Err(HttpError::not_sent(HttpErrorKind::Destination));
        }
        let url = current
            .url
            .join(link)
            .map_err(|_| HttpError::not_sent(HttpErrorKind::Destination))?;
        let target = HttpTarget {
            url,
            fingerprint: self.fingerprint.clone(),
        };
        self.check(&target)?;
        Ok(target)
    }
    pub(crate) fn check(&self, target: &HttpTarget) -> HttpResult<()> {
        let url = &target.url;
        let path = decoded_path(url.path())?;
        let path = path.trim_end_matches('/');
        if target.fingerprint != self.fingerprint
            || url.scheme() != "https"
            || url.origin() != self.base.origin()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
            || !(self.path.is_empty()
                || path == self.path
                || path.starts_with(&format!("{}/", self.path)))
        {
            return Err(HttpError::not_sent(HttpErrorKind::Destination));
        }
        Ok(())
    }
}
impl fmt::Debug for HttpScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpScope")
            .field("fingerprint", &self.fingerprint)
            .finish_non_exhaustive()
    }
}
/// Ephemeral credential capability, not serializable or cloneable. The scope
/// fingerprint prevents accidental forwarding between named connections.
pub struct HttpCredentials<'a> {
    fingerprint: String,
    authentication: HttpAuthentication,
    secret: &'a Secret,
}
impl HttpCredentials<'_> {
    pub fn kind(&self) -> HttpAuthentication {
        self.authentication
    }
    pub(crate) fn fingerprint(&self) -> &str {
        &self.fingerprint
    }
    pub(crate) fn secret(&self) -> &Secret {
        self.secret
    }
    pub(crate) fn header(&self) -> HttpResult<(&'static str, HeaderValue)> {
        let (name, prefix) = match self.authentication {
            HttpAuthentication::Bearer => ("authorization", "Bearer "),
            HttpAuthentication::Token => ("authorization", "token "),
            HttpAuthentication::PrivateToken => ("private-token", ""),
            HttpAuthentication::ApiKey => ("authorization", ""),
        };
        let mut value = HeaderValue::from_str(&format!("{prefix}{}", self.secret.expose()))
            .map_err(|_| HttpError::not_sent(HttpErrorKind::Authentication))?;
        value.set_sensitive(true);
        Ok((name, value))
    }
}
impl fmt::Debug for HttpCredentials<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HttpCredentials([REDACTED])")
    }
}
fn raw_url_check(value: &str) -> HttpResult<()> {
    if value.is_empty()
        || value.len() > 64 * 1024
        || value.chars().any(|c| c.is_control() || c.is_whitespace())
        || value.contains('\\')
        || value.contains('#')
    {
        return Err(HttpError::not_sent(HttpErrorKind::Destination));
    }
    let path = if let Some((_, rest)) = value.split_once("://") {
        let end = rest.find(['/', '?']).unwrap_or(rest.len());
        if rest[..end].contains('@') {
            return Err(HttpError::not_sent(HttpErrorKind::Destination));
        }
        &rest[end..]
    } else {
        value
    };
    decoded_path(path.split('?').next().unwrap_or(""))?;
    Ok(())
}
pub(super) fn decoded_path(value: &str) -> HttpResult<String> {
    let mut path = value.to_owned();
    for _ in 0..8 {
        if !path.contains('%') {
            if path.contains('\\')
                || path.chars().any(char::is_control)
                || path.split('/').any(|p| matches!(p, "." | ".."))
                || path.contains("//")
            {
                return Err(HttpError::not_sent(HttpErrorKind::Destination));
            }
            return Ok(path);
        }
        let bytes = path.as_bytes();
        let mut decoded = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' {
                let hex = |b: u8| {
                    if b.is_ascii_digit() {
                        Some(b - b'0')
                    } else if (b'a'..=b'f').contains(&b.to_ascii_lowercase()) {
                        Some(b.to_ascii_lowercase() - b'a' + 10)
                    } else {
                        None
                    }
                };
                let a = bytes
                    .get(i + 1)
                    .and_then(|b| hex(*b))
                    .ok_or(HttpError::not_sent(HttpErrorKind::Destination))?;
                let b = bytes
                    .get(i + 2)
                    .and_then(|b| hex(*b))
                    .ok_or(HttpError::not_sent(HttpErrorKind::Destination))?;
                decoded.push(a * 16 + b);
                i += 3;
            } else {
                decoded.push(bytes[i]);
                i += 1
            }
        }
        path = String::from_utf8(decoded)
            .map_err(|_| HttpError::not_sent(HttpErrorKind::Destination))?;
    }
    Err(HttpError::not_sent(HttpErrorKind::Destination))
}
