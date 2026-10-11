//! `field_events`: the history derived from git, ordered by `seq` — a
//! position in the commit graph — never by `ts` (I9). Activity, as-of
//! queries and changes-since all read from here.

use dit_model::{ChangeSummary, DayCount, FieldEvent, IssueId, StoredFieldEvent};
use rusqlite::{params, TransactionBehavior};

use crate::{Index, IndexError};

impl Index {
    /// Record observed field changes. Events are stamped with consecutive
    /// `seq` values in the order given — callers pass a walk in commit-graph
    /// order, which is what makes the numbering reproducible across rebuilds.
    /// Already-known events are skipped (a re-run backfill is a no-op), and
    /// the return value says how many rows actually landed.
    pub fn record_field_events(&mut self, events: &[FieldEvent]) -> Result<usize, IndexError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut seq: i64 = tx
            .query_row("SELECT COALESCE(MAX(seq), 0) FROM field_events", [], |r| {
                r.get(0)
            })
            .unwrap_or(0);
        let mut inserted = 0usize;
        {
            let mut stmt = tx.prepare(
                "INSERT OR IGNORE INTO field_events \
                 (seq, issue_id, field, old_value, new_value, author, commit_sha, parent_sha, ts, source) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            )?;
            for e in events {
                seq += 1;
                inserted += stmt.execute(params![
                    seq,
                    e.issue_id,
                    e.field,
                    e.old_value,
                    e.new_value,
                    e.author,
                    e.commit_sha,
                    e.parent_sha,
                    e.ts,
                    e.source.as_str(),
                ])?;
            }
        }
        tx.commit()?;
        Ok(inserted)
    }

    /// One page of the workspace's field history, newest first. `before_seq`
    /// is the cursor: pass the `seq` of the last row you received to get the
    /// next page. Paging by `seq` rather than by offset means a backfill
    /// landing mid-scroll cannot make rows repeat or vanish.
    pub fn activity(
        &self,
        before_seq: Option<i64>,
        limit: usize,
    ) -> Result<Vec<StoredFieldEvent>, IndexError> {
        let mut stmt = self.conn.prepare(
            "SELECT seq, issue_id, field, old_value, new_value, author, commit_sha, parent_sha, \
                    ts, source \
             FROM field_events \
             WHERE (?1 IS NULL OR seq < ?1) \
             ORDER BY seq DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![before_seq, limit as i64], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, String>(8)?,
                r.get::<_, String>(9)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (seq, issue_id, field, old, new, author, commit, parent, ts, source_raw) = row?;
            let source = dit_model::EventSource::parse(&source_raw).ok_or_else(|| {
                IndexError::Corrupt(format!("unknown event source `{source_raw}`"))
            })?;
            out.push(StoredFieldEvent {
                seq,
                issue_id,
                field,
                old_value: old,
                new_value: new,
                author,
                commit_sha: commit,
                parent_sha: parent,
                ts,
                source,
            });
        }
        Ok(out)
    }

    /// Events per calendar day from `since_day` (a `YYYY-MM-DD`) onward,
    /// oldest first. This is the one place a timestamp is allowed to decide
    /// anything, and only because "which day did this land on" is a question
    /// about wall clocks by definition.
    pub fn activity_days(&self, since_day: &str) -> Result<Vec<DayCount>, IndexError> {
        let mut stmt = self.conn.prepare(
            "SELECT substr(ts, 1, 10) AS day, COUNT(*) FROM field_events \
             WHERE substr(ts, 1, 10) >= ?1 GROUP BY day ORDER BY day",
        )?;
        let rows = stmt.query_map(params![since_day], |r| {
            Ok(DayCount {
                day: r.get::<_, String>(0)?,
                count: r.get::<_, i64>(1)? as usize,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// The status of every issue that existed at `cutoff_seq`, as it stood
    /// then (DESIGN.md §14.3b). Three things make this correct, and all three
    /// are lessons from running it:
    ///
    ///  - The latest `seq` decides, never the latest timestamp: a merge
    ///    commit diffed per parent produces rows with identical timestamps,
    ///    and ordering by those returns two contradictory current values.
    ///  - `source = 'file'` only: mixing file and derived events into one
    ///    status timeline silently applies last-writer-wins, whereas
    ///    effective status is `resolve(file, derived)`.
    ///  - Issues not yet born simply have no events at or below the cutoff,
    ///    so they never appear.
    pub fn status_as_of(&self, cutoff_seq: i64) -> Result<Vec<(String, String)>, IndexError> {
        let mut stmt = self.conn.prepare(
            "SELECT e.issue_id, e.new_value FROM field_events e \
             WHERE e.field = 'status' AND e.source = 'file' AND e.seq <= ?1 \
               AND e.seq = (SELECT MAX(i.seq) FROM field_events i \
                            WHERE i.issue_id = e.issue_id AND i.field = 'status' \
                              AND i.source = 'file' AND i.seq <= ?1) \
             ORDER BY e.issue_id",
        )?;
        let rows = stmt.query_map(params![cutoff_seq], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, status) = row?;
            // A status set to nothing is a deleted issue, not a board entry.
            if let Some(status) = status {
                out.push((id, status));
            }
        }
        Ok(out)
    }

    /// What changed after `cutoff_seq`, counted. `terminal_statuses` names
    /// what this workspace calls done — the workflow is configurable, so the
    /// caller supplies it rather than this layer guessing.
    pub fn changes_since(
        &self,
        cutoff_seq: i64,
        terminal_statuses: &[String],
    ) -> Result<ChangeSummary, IndexError> {
        let touched: i64 = self.conn.query_row(
            "SELECT COUNT(DISTINCT issue_id) FROM field_events WHERE seq > ?1",
            params![cutoff_seq],
            |r| r.get(0),
        )?;
        // Born since: every event this issue has is after the cutoff.
        let created: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM (SELECT issue_id FROM field_events \
             GROUP BY issue_id HAVING MIN(seq) > ?1)",
            params![cutoff_seq],
            |r| r.get(0),
        )?;
        let reprioritized: i64 = self.conn.query_row(
            "SELECT COUNT(DISTINCT issue_id) FROM field_events \
             WHERE field = 'priority' AND seq > ?1",
            params![cutoff_seq],
            |r| r.get(0),
        )?;
        let mut finished = 0i64;
        if !terminal_statuses.is_empty() {
            // One parameter per status: a workflow has a handful of them, and
            // building the list by hand keeps the values bound rather than
            // interpolated.
            let placeholders = (2..terminal_statuses.len() + 2)
                .map(|n| format!("?{n}"))
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "SELECT COUNT(DISTINCT issue_id) FROM field_events \
                 WHERE field = 'status' AND seq > ?1 AND new_value IN ({placeholders})"
            );
            let mut values: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(cutoff_seq)];
            for status in terminal_statuses {
                values.push(Box::new(status.clone()));
            }
            let refs: Vec<&dyn rusqlite::ToSql> = values.iter().map(|v| v.as_ref()).collect();
            finished = self.conn.query_row(&sql, refs.as_slice(), |r| r.get(0))?;
        }
        Ok(ChangeSummary {
            touched: touched as usize,
            created: created as usize,
            finished: finished as usize,
            reprioritized: reprioritized as usize,
        })
    }

    /// The last `seq` the index has recorded — "now" for time travel. Zero
    /// when nothing has been indexed yet.
    /// The history position a date range starts from: the highest `seq` among the
    /// events whose day falls before `day` (`YYYY-MM-DD`), or 0 when none does, so
    /// the whole history lies inside the range. The day boundary is the only use
    /// of `ts` here; the position itself is a `seq`, never a timestamp ordering
    /// (invariant 9). A date maps to a position only through an author's clock,
    /// which is exactly what "the last 30 days" asks about.
    pub fn last_seq_before_day(&self, day: &str) -> Result<i64, IndexError> {
        Ok(self.conn.query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM field_events WHERE substr(ts, 1, 10) < ?1",
            params![day],
            |r| r.get(0),
        )?)
    }

    pub fn max_event_seq(&self) -> Result<i64, IndexError> {
        Ok(self
            .conn
            .query_row("SELECT COALESCE(MAX(seq), 0) FROM field_events", [], |r| {
                r.get(0)
            })?)
    }

    /// Every stored event that rode in on one of `commits`, in event order.
    /// The range is chosen by commit id because `seq` does not survive a
    /// full reindex — a cursor remembered across a sync points at nothing.
    pub fn field_events_in_commits(
        &self,
        commits: &[String],
    ) -> Result<Vec<StoredFieldEvent>, IndexError> {
        let mut out = Vec::new();
        // SQLite caps bound parameters; a few hundred per statement stays
        // far below every build's limit.
        for chunk in commits.chunks(500) {
            let placeholders = (1..=chunk.len())
                .map(|n| format!("?{n}"))
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "SELECT seq, issue_id, field, old_value, new_value, author, commit_sha, \
                 parent_sha, ts, source FROM field_events \
                 WHERE commit_sha IN ({placeholders}) ORDER BY seq"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, String>(8)?,
                    r.get::<_, String>(9)?,
                ))
            })?;
            for row in rows {
                let (seq, issue_id, field, old, new, author, commit, parent, ts, source_raw) = row?;
                let source = dit_model::EventSource::parse(&source_raw).ok_or_else(|| {
                    IndexError::Corrupt(format!("unknown event source `{source_raw}`"))
                })?;
                out.push(StoredFieldEvent {
                    seq,
                    issue_id,
                    field,
                    old_value: old,
                    new_value: new,
                    author,
                    commit_sha: commit,
                    parent_sha: parent,
                    ts,
                    source,
                });
            }
        }
        out.sort_by_key(|e| e.seq);
        Ok(out)
    }

    /// Stored events for one issue (optionally one field), in event order.
    /// Ordered by `seq` — the position in the commit graph — because merge
    /// commits carry several identical timestamps and any timestamp ordering
    /// contradicts itself there.
    pub fn field_events(
        &self,
        issue_id: &IssueId,
        field: Option<&str>,
    ) -> Result<Vec<StoredFieldEvent>, IndexError> {
        let mut stmt = self.conn.prepare(
            "SELECT seq, field, old_value, new_value, author, commit_sha, parent_sha, ts, source \
             FROM field_events WHERE issue_id = ?1 AND (?2 IS NULL OR field = ?2) ORDER BY seq",
        )?;
        let rows = stmt.query_map(params![issue_id.as_str(), field], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, String>(8)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (seq, f, old, new, author, commit, parent, ts, source_raw) = row?;
            let source = dit_model::EventSource::parse(&source_raw).ok_or_else(|| {
                IndexError::Corrupt(format!("unknown event source `{source_raw}`"))
            })?;
            out.push(StoredFieldEvent {
                seq,
                issue_id: issue_id.as_str().to_owned(),
                field: f,
                old_value: old,
                new_value: new,
                author,
                commit_sha: commit,
                parent_sha: parent,
                ts,
                source,
            });
        }
        Ok(out)
    }
}
