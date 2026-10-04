//! Health checks — what `dit doctor` prints and the server reports.

/// How serious a finding is. `Error` means the next write will fail or data
/// is at risk; `Warn` means degraded but working; `Ok` is a check that
/// passed and is worth saying so about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticLevel {
    Ok,
    Warn,
    Error,
}

/// One finding. `code` is a stable identifier so output can be grepped and
/// tests can assert on a check without matching prose.
#[derive(Debug, Clone, PartialEq)]
pub struct Diagnostic {
    pub level: DiagnosticLevel,
    pub code: &'static str,
    pub message: String,
}

impl Diagnostic {
    /// A check that passed.
    pub fn ok(code: &'static str, message: impl Into<String>) -> Diagnostic {
        Diagnostic {
            level: DiagnosticLevel::Ok,
            code,
            message: message.into(),
        }
    }

    /// A finding worth acting on that leaves the workspace usable.
    pub fn warn(code: &'static str, message: impl Into<String>) -> Diagnostic {
        Diagnostic {
            level: DiagnosticLevel::Warn,
            code,
            message: message.into(),
        }
    }

    /// A finding that breaks the workspace until it is fixed.
    pub fn error(code: &'static str, message: impl Into<String>) -> Diagnostic {
        Diagnostic {
            level: DiagnosticLevel::Error,
            code,
            message: message.into(),
        }
    }
}

/// What the installed git means for this workspace. Too old is an error: a
/// new workspace's first command would fail, and older gits have not been
/// run against the history and merge paths at all.
pub(crate) fn git_version(
    found: Result<dit_vcs::git::GitVersion, dit_vcs::VcsError>,
) -> Diagnostic {
    let min = dit_vcs::git::MIN_GIT_VERSION;
    match found {
        Ok(v) if v >= min => Diagnostic::ok("git-version", format!("git {v}")),
        Ok(v) => Diagnostic::error(
            "git-version",
            format!("git {v} is older than {min}, the oldest DIT can drive — upgrade git"),
        ),
        Err(e) => Diagnostic::error("git-version", format!("cannot tell the git version: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dit_vcs::git::GitVersion;

    fn version(minor: u32) -> GitVersion {
        GitVersion {
            major: 2,
            minor,
            patch: 0,
        }
    }

    #[test]
    fn a_git_older_than_the_minimum_is_an_error_naming_both_versions() {
        let d = git_version(Ok(version(27)));
        assert_eq!(d.level, DiagnosticLevel::Error);
        assert!(
            d.message.contains("2.27.0") && d.message.contains("2.28.0"),
            "{}",
            d.message
        );
    }

    #[test]
    fn the_minimum_itself_is_enough() {
        assert_eq!(git_version(Ok(version(28))).level, DiagnosticLevel::Ok);
    }

    #[test]
    fn a_missing_git_is_an_error() {
        let d = git_version(Err(dit_vcs::VcsError::GitMissing));
        assert_eq!(d.level, DiagnosticLevel::Error);
        assert!(d.message.contains("not installed"), "{}", d.message);
    }
}
