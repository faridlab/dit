//! Commands a reader can run next. A follow-up is an argument list DIT
//! builds from constants, workspace names, ids and the reader's own alias —
//! never from text someone wrote in the workspace, which a reader's shell
//! would then run.

/// A command a reader can run next, as an argument list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowUp {
    pub argv: Vec<String>,
}

impl FollowUp {
    /// `dit [-W <workspace>] <rest…>`. Nothing in `rest` may come from an
    /// issue, a comment or a page: these lines are made to be run.
    pub fn dit(workspace: Option<&str>, rest: &[&str]) -> FollowUp {
        let named = workspace.map(|name| ["-W", name]);
        FollowUp {
            argv: std::iter::once("dit")
                .chain(named.into_iter().flatten())
                .chain(rest.iter().copied())
                .map(str::to_owned)
                .collect(),
        }
    }

    /// The command as one POSIX shell line, every argument reaching the
    /// program exactly as it stands in `argv`.
    pub fn shell(&self) -> String {
        self.argv
            .iter()
            .map(|arg| shell_quote(arg))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// One argument as a POSIX shell word: left alone when every byte is safe
/// unquoted, single-quoted otherwise.
pub fn shell_quote(arg: &str) -> String {
    let safe = |b: u8| b.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&b);
    if !arg.is_empty() && arg.bytes().all(safe) {
        arg.to_owned()
    } else {
        format!("'{}'", arg.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn plain_words_are_left_alone() {
        for word in ["issue", "01MB0KJCS4MH855CXQ2R7VN8AB", "docs/a-b.md"] {
            assert_eq!(shell_quote(word), word);
        }
    }

    #[test]
    fn anything_else_is_single_quoted() {
        for (word, quoted) in [
            ("#1", "'#1'"),
            ("a b", "'a b'"),
            ("it's", r"'it'\''s'"),
            ("", "''"),
            ("$(x)", "'$(x)'"),
        ] {
            assert_eq!(shell_quote(word), quoted);
        }
    }

    #[test]
    fn a_named_workspace_goes_before_the_command() {
        let show = ["issue", "show", "#1"];
        assert_eq!(
            FollowUp::dit(Some("acme"), &show).shell(),
            "dit -W acme issue show '#1'"
        );
        assert_eq!(FollowUp::dit(None, &show).shell(), "dit issue show '#1'");
    }

    #[cfg(unix)]
    #[test]
    fn a_quoted_word_round_trips_through_sh() {
        for word in [
            "#1",
            "a b",
            "it's",
            "$(echo x)",
            "`x`",
            "two\nlines",
            "é 下書き",
        ] {
            let out = std::process::Command::new("sh")
                .args(["-c", &format!("printf %s {}", shell_quote(word))])
                .output()
                .unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout), word);
        }
    }
}
