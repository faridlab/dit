//! How issues relate (ADR 0033): the dependency kinds the graph walks, and
//! where a wiki link was written. Links are derived from the text and live
//! only in the index; dependencies are frontmatter fields.

use serde::{Deserialize, Serialize};

/// An edge of the dependency graph: an issue waits on another, or is fed
/// by it. `fed_by` never gates readiness (ADR 0020); both are dependencies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DependencyKind {
    /// `blocked_by`: the issue cannot be picked until the other is through
    /// the gate.
    BlockedBy,
    /// `fed_by`: the other issue's output flows into this one.
    FedBy,
}

impl DependencyKind {
    /// The frontmatter field this edge comes from.
    pub fn field(self) -> &'static str {
        match self {
            DependencyKind::BlockedBy => "blocked_by",
            DependencyKind::FedBy => "fed_by",
        }
    }
}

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
    fn a_dependency_names_the_field_it_comes_from() {
        assert_eq!(DependencyKind::BlockedBy.field(), "blocked_by");
        assert_eq!(DependencyKind::FedBy.field(), "fed_by");
    }

    #[test]
    fn every_source_reads_back_as_itself() {
        for source in [LinkSource::Issue, LinkSource::Comment, LinkSource::Doc] {
            assert_eq!(LinkSource::parse(source.as_str()), Some(source));
        }
        assert_eq!(LinkSource::parse("page"), None);
    }
}
