//! The board view: workflow columns with their issues, computed at read time.

use dit_index::IndexedIssue;
use time::OffsetDateTime;

use crate::{Dit, DitError};

/// A rendered board. Columns appear in workflow declaration order; issues are
/// ordered so the most urgent work is read first.
#[derive(Debug, Clone, PartialEq)]
pub struct Board {
    pub columns: Vec<BoardColumn>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BoardColumn {
    pub status: String,
    pub label: String,
    pub wip_limit: Option<u32>,
    pub issues: Vec<IndexedIssue>,
}

impl BoardColumn {
    /// True when the column holds more than its declared limit. Computed
    /// here, never stored — a limit breach is a live fact about today, not a
    /// property of any issue.
    pub fn over_limit(&self) -> bool {
        self.wip_limit
            .is_some_and(|limit| self.issues.len() > limit as usize)
    }
}

impl Dit {
    /// The board: workflow columns in declaration order, issues sorted most
    /// urgent first. Issues whose status is not in the workflow land in a
    /// trailing unnamed column rather than vanishing.
    pub fn board(&self) -> Result<Board, DitError> {
        let compiled = dit_query::compile(
            &dit_query::Query {
                filter: None,
                order: vec![],
                limit: Some(10_000),
            },
            None,
            OffsetDateTime::now_utc(),
        )
        .map_err(dit_query::QueryError::from)?;
        let mut issues = self.index.list_issues(&compiled)?;

        // Urgent first; among equals, newest first. Issues without a
        // priority sort last rather than first.
        issues.sort_by(|a, b| {
            b.issue
                .priority
                .unwrap_or(dit_model::Priority::P4)
                .cmp(&a.issue.priority.unwrap_or(dit_model::Priority::P4))
                .then_with(|| b.issue.created.cmp(&a.issue.created))
        });

        let mut columns: Vec<BoardColumn> = self
            .workflow
            .board_columns()
            .map(|s| BoardColumn {
                status: s.id.clone(),
                label: s.label.clone(),
                wip_limit: s.wip_limit,
                issues: vec![],
            })
            .collect();
        let mut strays = Vec::new();
        for issue in issues {
            match columns.iter_mut().find(|c| c.status == issue.issue.status) {
                Some(col) => col.issues.push(issue),
                None => strays.push(issue),
            }
        }
        if !strays.is_empty() {
            columns.push(BoardColumn {
                status: String::new(),
                label: "not in workflow".into(),
                wip_limit: None,
                issues: strays,
            });
        }
        Ok(Board { columns })
    }
}
