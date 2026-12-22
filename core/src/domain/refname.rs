/// Validation for branch and tag names using `git check-ref-format` rules.
/// Used before create/rename so the UI can explain the exact violation instead
/// of surfacing git's raw error (2.10.4).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefNameError {
    Empty,
    LeadingDot,
    TrailingDot,
    LeadingDash,
    TrailingSlash,
    ConsecutiveSlashes,
    DoubleDot,
    ControlOrSpace,
    Forbidden(char),
    ComponentStartsWithDot,
    ComponentEndsWithLock,
    AtBrace,
    LoneAt,
}

impl RefNameError {
    pub fn message_key(self) -> &'static str {
        match self {
            Self::Empty => "refname.empty",
            Self::LeadingDot => "refname.leading_dot",
            Self::TrailingDot => "refname.trailing_dot",
            Self::LeadingDash => "refname.leading_dash",
            Self::TrailingSlash => "refname.trailing_slash",
            Self::ConsecutiveSlashes => "refname.consecutive_slashes",
            Self::DoubleDot => "refname.double_dot",
            Self::ControlOrSpace => "refname.control_or_space",
            Self::Forbidden(_) => "refname.forbidden_char",
            Self::ComponentStartsWithDot => "refname.component_start_dot",
            Self::ComponentEndsWithLock => "refname.component_lock",
            Self::AtBrace => "refname.at_brace",
            Self::LoneAt => "refname.lone_at",
        }
    }
}

pub fn validate_ref_name(name: &str) -> Result<(), RefNameError> {
    if name.is_empty() {
        return Err(RefNameError::Empty);
    }
    if name.starts_with('.') {
        return Err(RefNameError::LeadingDot);
    }
    if name.ends_with('.') {
        return Err(RefNameError::TrailingDot);
    }
    // A leading dash would be parsed as a command-line flag by some git
    // subcommands even with argument arrays.
    if name.starts_with('-') {
        return Err(RefNameError::LeadingDash);
    }
    if name.ends_with('/') {
        return Err(RefNameError::TrailingSlash);
    }
    if name.contains("..") {
        return Err(RefNameError::DoubleDot);
    }
    if name.contains("@{") {
        return Err(RefNameError::AtBrace);
    }
    if name == "@" {
        return Err(RefNameError::LoneAt);
    }
    if name.contains("//") {
        return Err(RefNameError::ConsecutiveSlashes);
    }
    for ch in name.chars() {
        if ch.is_control() || ch == ' ' {
            return Err(RefNameError::ControlOrSpace);
        }
        match ch {
            '~' | '^' | ':' | '?' | '*' | '[' | '\\' => return Err(RefNameError::Forbidden(ch)),
            _ => {}
        }
    }
    for component in name.split('/') {
        if component.is_empty() {
            return Err(RefNameError::ConsecutiveSlashes);
        }
        if component.starts_with('.') {
            return Err(RefNameError::ComponentStartsWithDot);
        }
        if component.ends_with(".lock") {
            return Err(RefNameError::ComponentEndsWithLock);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_normal_names() {
        for name in [
            "main",
            "feature/login",
            "release/2.0",
            "用户/修复",
            "v1.0.0",
        ] {
            assert!(validate_ref_name(name).is_ok(), "{name}");
        }
    }

    #[test]
    fn rejects_structural_problems() {
        assert_eq!(validate_ref_name(""), Err(RefNameError::Empty));
        assert_eq!(validate_ref_name(".hidden"), Err(RefNameError::LeadingDot));
        assert_eq!(validate_ref_name("topic."), Err(RefNameError::TrailingDot));
        assert_eq!(validate_ref_name("-x"), Err(RefNameError::LeadingDash));
        assert_eq!(validate_ref_name("a/"), Err(RefNameError::TrailingSlash));
        assert_eq!(
            validate_ref_name("a//b"),
            Err(RefNameError::ConsecutiveSlashes)
        );
        assert_eq!(validate_ref_name("a..b"), Err(RefNameError::DoubleDot));
        assert_eq!(validate_ref_name("a@{1}"), Err(RefNameError::AtBrace));
        assert_eq!(validate_ref_name("@"), Err(RefNameError::LoneAt));
        assert_eq!(
            validate_ref_name("a/.b"),
            Err(RefNameError::ComponentStartsWithDot)
        );
        assert_eq!(
            validate_ref_name("a/b.lock"),
            Err(RefNameError::ComponentEndsWithLock)
        );
    }

    #[test]
    fn rejects_forbidden_characters() {
        for ch in [' ', '\t', '~', '^', ':', '?', '*', '[', '\\'] {
            let name = format!("a{ch}b");
            assert!(validate_ref_name(&name).is_err(), "{name}");
        }
    }
}
