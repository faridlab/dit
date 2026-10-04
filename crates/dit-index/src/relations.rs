//! What the relation reads of ADR 0033 need from the issue tables: every
//! dependency edge, an epic's children, and every issue's status. The graph
//! itself is walked in `dit-core`; these are its raw edges.

use dit_model::{DependencyKind, IssueId};
use rusqlite::params;

use crate::{Index, IndexError};

/// One dependency edge: `issue` waits on (or is fed by) `on`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyEdge {
    pub issue: String,
    pub on: String,
    pub kind: DependencyKind,
}

impl Index {
    /// Every `blocked_by` and `fed_by` edge in the workspace, in file order
    /// per issue. Unbounded on purpose: a graph walk over a page of the
    /// edges would find paths that are not there and miss ones that are.
    pub fn dependency_edges(&self) -> Result<Vec<DependencyEdge>, IndexError> {
        let mut stmt = self.conn.prepare(
            "SELECT issue_id, blocked_by_id, 'blocked_by', pos FROM issue_blocked_by \
             UNION ALL \
             SELECT issue_id, fed_by_id, 'fed_by', pos FROM issue_fed_by \
             ORDER BY 1, 3, 4",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (issue, on, kind) = row?;
            let kind = match kind.as_str() {
                "blocked_by" => DependencyKind::BlockedBy,
                _ => DependencyKind::FedBy,
            };
            out.push(DependencyEdge { issue, on, kind });
        }
        Ok(out)
    }

    /// The issues whose `epic` is `epic`, by number then id.
    pub fn epic_children(&self, epic: &IssueId) -> Result<Vec<IssueId>, IndexError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM issues WHERE epic = ?1 ORDER BY number IS NULL, number, id")?;
        let rows = stmt.query_map(params![epic.as_str()], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            let raw = row?;
            out.push(
                IssueId::parse(&raw)
                    .map_err(|e| IndexError::Corrupt(format!("issue id `{raw}`: {e}")))?,
            );
        }
        Ok(out)
    }

    /// Every issue's id and status — what a walk over the whole graph needs
    /// to tell open work from finished work.
    pub fn issue_statuses(&self) -> Result<Vec<(IssueId, String)>, IndexError> {
        let mut stmt = self.conn.prepare("SELECT id, status FROM issues")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (raw, status) = row?;
            let id = IssueId::parse(&raw)
                .map_err(|e| IndexError::Corrupt(format!("issue id `{raw}`: {e}")))?;
            out.push((id, status));
        }
        Ok(out)
    }
}
