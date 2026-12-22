//! Remote configuration model (2.11.1 Manage Remotes).
//! Validation happens before invoking git so the UI can explain the problem.

use super::refname::{validate_ref_name, RefNameError};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteConfig {
    pub name: String,
    pub url: String,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RemoteError {
    #[error("remote.name")]
    InvalidName(RefNameError),
    #[error("remote.empty_url")]
    EmptyUrl,
    #[error("remote.invalid_url")]
    InvalidUrl,
}

impl RemoteError {
    pub fn message_key(&self) -> &'static str {
        match self {
            Self::InvalidName(_) => "remote.invalid_name",
            Self::EmptyUrl => "remote.empty_url",
            Self::InvalidUrl => "remote.invalid_url",
        }
    }
}

impl RemoteConfig {
    pub fn new(name: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            url: url.into(),
        }
    }

    pub fn validate(&self) -> Result<(), RemoteError> {
        let name = self.name.trim();
        // Remote names become ref components; reject names that are unsafe as
        // refs and anything starting with '-' (would be parsed as a flag).
        validate_ref_name(name).map_err(RemoteError::InvalidName)?;
        let url = self.url.trim();
        if url.is_empty() {
            return Err(RemoteError::EmptyUrl);
        }
        if url.starts_with('-') || url.chars().any(char::is_control) {
            return Err(RemoteError::InvalidUrl);
        }
        Ok(())
    }
}

/// Default remote name when none is configured; matches git's convention used
/// by push hints (2.10.3).
pub const DEFAULT_REMOTE: &str = "origin";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_common_remote_shapes() {
        for (name, url) in [
            ("origin", "https://example.com/repo.git"),
            ("origin", "git@example.com:team/repo.git"),
            ("backup", "C:/repos/mirror.git"),
            ("fork-2", "ssh://user@host:2222/repo"),
        ] {
            assert!(
                RemoteConfig::new(name, url).validate().is_ok(),
                "{name} {url}"
            );
        }
    }

    #[test]
    fn rejects_bad_names() {
        assert!(matches!(
            RemoteConfig::new("bad name", "url").validate(),
            Err(RemoteError::InvalidName(_))
        ));
        assert!(RemoteConfig::new("", "url").validate().is_err());
        assert!(RemoteConfig::new("-x", "url").validate().is_err());
    }

    #[test]
    fn rejects_bad_urls() {
        assert_eq!(
            RemoteConfig::new("origin", "  ").validate(),
            Err(RemoteError::EmptyUrl)
        );
        assert_eq!(
            RemoteConfig::new("origin", "-oops").validate(),
            Err(RemoteError::InvalidUrl)
        );
        assert_eq!(
            RemoteConfig::new("origin", "bad\u{7}url").validate(),
            Err(RemoteError::InvalidUrl)
        );
    }
}
