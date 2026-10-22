//! Wiki links (ADR 0033): one row per link an issue body, a comment or a
//! doc page makes, derived from the parsed text. A target is kept as written
//! and resolved by joining on `issues.short_ref` when read, so a rebuild or a
//! new issue never leaves an answer stale.

use dit_model::{IssueId, LinkSource};
use rusqlite::{params, Transaction, TransactionBehavior};

use crate::{Index, IndexError};

/// One link as the index holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredLink {
    /// What the link was written in.
    pub source_kind: LinkSource,
    /// The issue id, comment id or page path it was written in.
    pub source: String,
    /// The issue a body or comment belongs to; `None` for a page.
    pub issue_id: Option<String>,
    /// The target as written: a short ref, or a page path.
    pub target: String,
}

/// Replace every link one source makes, inside the caller's transaction.
pub(crate) fn replace_links(
    tx: &Transaction<'_>,
    kind: LinkSource,
    source: &str,
    issue_id: Option<&str>,
    targets: &[String],
) -> Result<(), IndexError> {
    tx.execute(
        "DELETE FROM links WHERE source_kind = ?1 AND source = ?2",
        params![kind.as_str(), source],
    )?;
    for (seq, target) in targets.iter().enumerate() {
        tx.execute(
            "INSERT OR IGNORE INTO links (source_kind, source, issue_id, target, seq) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![kind.as_str(), source, issue_id, target, seq as i64],
        )?;
    }
    Ok(())
}

impl Index {
    /// Index the links a doc page makes, replacing what it made before.
    pub fn replace_doc_links(&mut self, path: &str, targets: &[String]) -> Result<(), IndexError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        replace_links(&tx, LinkSource::Doc, path, None, targets)?;
        tx.commit()?;
        Ok(())
    }

    /// Forget the links a doc page made — it was deleted.
    pub fn remove_doc_links(&mut self, path: &str) -> Result<(), IndexError> {
        self.conn.execute(
            "DELETE FROM links WHERE source_kind = 'doc' AND source = ?1",
            params![path],
        )?;
        Ok(())
    }

    /// Forget every page's links, before a rebuild reads the pages again.
    pub fn clear_doc_links(&mut self) -> Result<(), IndexError> {
        self.conn
            .execute("DELETE FROM links WHERE source_kind = 'doc'", [])?;
        Ok(())
    }

    /// The links a doc page makes — the issues a decision applies to.
    pub fn links_from_doc(&self, path: &str) -> Result<Vec<StoredLink>, IndexError> {
        self.links_where(
            "l.source_kind = 'doc' AND l.source = ?1 ORDER BY l.seq",
            path,
        )
    }

    /// The links an issue makes: its body first, then its comments oldest
    /// first, each in the order written.
    pub fn links_from_issue(&self, id: &IssueId) -> Result<Vec<StoredLink>, IndexError> {
        self.links_where(
            "l.issue_id = ?1 ORDER BY CASE l.source_kind WHEN 'issue' THEN 0 ELSE 1 END, \
             c.at, l.source, l.seq",
            id.as_str(),
        )
    }

    /// Every link whose target is `target` — for an issue, its short ref —
    /// from bodies, comments and pages.
    pub fn links_to(&self, target: &str) -> Result<Vec<StoredLink>, IndexError> {
        self.links_where(
            "l.target = ?1 ORDER BY l.source_kind, l.source, l.seq",
            target,
        )
    }

    fn links_where(&self, clause: &str, arg: &str) -> Result<Vec<StoredLink>, IndexError> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT l.source_kind, l.source, l.issue_id, l.target FROM links l \
             LEFT JOIN comments c ON l.source_kind = 'comment' AND c.id = l.source \
             WHERE {clause}"
        ))?;
        let rows = stmt.query_map(params![arg], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (kind, source, issue_id, target) = row?;
            let source_kind = LinkSource::parse(&kind)
                .ok_or_else(|| IndexError::Corrupt(format!("unknown link source `{kind}`")))?;
            out.push(StoredLink {
                source_kind,
                source,
                issue_id,
                target,
            });
        }
        Ok(out)
    }
}
