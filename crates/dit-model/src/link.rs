//! Wiki links between issues and pages (DESIGN §4.3, ADR 0033): where a
//! link was written. The link itself is derived from the text and lives
//! only in the index.

use serde::{Deserialize, Serialize};

/// What a wiki link was written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkSource {
    /// An issue's body.
    Issue,
    /// A comment on an issue.
    Comment,
    /// A doc page.
    Doc,
}

impl LinkSource {
    /// The spelling the index stores and the wire carries.
    pub fn as_str(self) -> &'static str {
        match self {
            LinkSource::Issue => "issue",
            LinkSource::Comment => "comment",
            LinkSource::Doc => "doc",
        }
    }

    /// The inverse of [`LinkSource::as_str`]; anything else is not a source.
    pub fn parse(text: &str) -> Option<LinkSource> {
        match text {
            "issue" => Some(LinkSource::Issue),
            "comment" => Some(LinkSource::Comment),
            "doc" => Some(LinkSource::Doc),
            _ => None,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn every_source_reads_back_as_itself() {
        for source in [LinkSource::Issue, LinkSource::Comment, LinkSource::Doc] {
            assert_eq!(LinkSource::parse(source.as_str()), Some(source));
        }
        assert_eq!(LinkSource::parse("page"), None);
    }
}
