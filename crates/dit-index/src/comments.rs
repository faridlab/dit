//! Comments: one row per comment file, threaded by `reply_to`.

use dit_model::{Comment, IssueId};
use rusqlite::{params, TransactionBehavior};

use crate::{Index, IndexError};

/// One row of the workspace-wide comment feed: the comment plus enough of
/// its issue to render a feed line without a second lookup per row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceComment {
    pub comment: Comment,
    pub issue_id: IssueId,
    /// `Some(12)` displays as `#12`; `None` until the issue is numbered, or
    /// when the issue is no longer indexed.
    pub number: Option<u32>,
    /// Empty when the issue is gone — a comment outlives its subject in the
    /// index only until the next state rebuild, but the feed must not die
    /// on that window.
    pub title: String,
}

impl Index {
    pub fn upsert_comment(
        &mut self,
        issue_id: &IssueId,
        comment: &Comment,
    ) -> Result<(), IndexError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO comments (id, issue_id, author, at, reply_to, body) \
             VALUES (?1,?2,?3,?4,?5,?6) \
             ON CONFLICT(id) DO UPDATE SET author=?3, at=?4, reply_to=?5, body=?6",
            params![
                comment.id.as_str(),
                issue_id.as_str(),
                comment.author,
                comment.created,
                comment.reply_to.map(|r| r.as_str().to_owned()),
                comment.body
            ],
        )?;
        crate::links::replace_links(
            &tx,
            dit_model::LinkSource::Comment,
            comment.id.as_str(),
            Some(issue_id.as_str()),
            &dit_parse::wiki_links(&comment.body),
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn remove_comment(&mut self, comment_id: &IssueId) -> Result<(), IndexError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM comments WHERE id = ?1",
            params![comment_id.as_str()],
        )?;
        tx.execute(
            "DELETE FROM links WHERE source_kind = 'comment' AND source = ?1",
            params![comment_id.as_str()],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// All comments of one issue, oldest first.
    pub fn comments_for(&self, issue_id: &IssueId) -> Result<Vec<Comment>, IndexError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, author, at, reply_to, body FROM comments WHERE issue_id = ?1 \
             ORDER BY at, id",
        )?;
        let rows = stmt.query_map(params![issue_id.as_str()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, author, at, reply_to, body) = row?;
            out.push(Comment {
                id: IssueId::parse(&id)
                    .map_err(|e| IndexError::Corrupt(format!("comment id `{id}`: {e}")))?,
                author,
                created: at,
                reply_to: reply_to
                    .map(|r| {
                        IssueId::parse(&r).map_err(|e| {
                            IndexError::Corrupt(format!("comment `{id}` reply_to `{r}`: {e}"))
                        })
                    })
                    .transpose()?,
                body,
            });
        }
        Ok(out)
    }

    /// The most recent comments across every issue, newest first by their
    /// `created` stamp (comment order is a wall-clock question by definition —
    /// comments are append-only files with no `seq`). The issue is joined in
    /// so a feed line renders without a lookup per row; a comment whose issue
    /// is not indexed still appears, with an empty title.
    pub fn recent_comments(&self, limit: usize) -> Result<Vec<WorkspaceComment>, IndexError> {
        let mut stmt = self.conn.prepare(
            "SELECT c.id, c.issue_id, c.author, c.at, c.reply_to, c.body, i.number, i.title \
             FROM comments c LEFT JOIN issues i ON i.id = c.issue_id \
             ORDER BY c.at DESC, c.id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, Option<i64>>(6)?,
                r.get::<_, Option<String>>(7)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, issue_id, author, at, reply_to, body, number, title) = row?;
            out.push(WorkspaceComment {
                comment: Comment {
                    id: IssueId::parse(&id)
                        .map_err(|e| IndexError::Corrupt(format!("comment id `{id}`: {e}")))?,
                    author,
                    created: at,
                    reply_to: reply_to
                        .map(|r| {
                            IssueId::parse(&r).map_err(|e| {
                                IndexError::Corrupt(format!("comment `{id}` reply_to `{r}`: {e}"))
                            })
                        })
                        .transpose()?,
                    body,
                },
                issue_id: IssueId::parse(&issue_id)
                    .map_err(|e| IndexError::Corrupt(format!("issue id `{issue_id}`: {e}")))?,
                number: number.map(|n| n as u32),
                title: title.unwrap_or_default(),
            });
        }
        Ok(out)
    }
}
