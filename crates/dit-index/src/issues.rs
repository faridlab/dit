//! The `issues` table and the sets that hang off it (assignees, labels,
//! blockers, flows, …): writing an issue's row, and every read that answers
//! with issues — by id, by DQL query, by full-text search, by number.

use crate::write::Write;
use dit_model::{AiContextRead, Issue, IssueId};
use dit_query::{compile, Compiled, Query, SqlVal};
use rusqlite::{params, OptionalExtension};
use time::OffsetDateTime;

use crate::{Index, IndexError};

/// An issue as stored: the typed aggregate plus the facts only the index
/// knows — where the file lives and which blob it was read from.
#[derive(Debug, Clone, PartialEq)]
pub struct IndexedIssue {
    pub issue: Issue,
    pub path: String,
    pub blob_sha: String,
}

/// The column list every issue SELECT shares, in a fixed order. Hand-written
/// SELECTs drifting out of step with the schema is the known failure mode of
/// this file, so there is exactly one list — pinned against `SCHEMA` by test.
pub(crate) const ISSUE_SELECT: &str = "path, blob_sha, title, type, status, priority, reporter, epic, \
     estimate, sprint, due, start, lane, claimed_by, claimed_at, created, updated, body, number, env, ai_context";

/// The default row cap when a query names no limit. A cap exists because the
/// API serves people, not exports; a workspace that genuinely holds more
/// matching issues pages with an explicit limit.
pub const DEFAULT_LIMIT: u32 = 500;

/// Replace a side-table's rows for one issue with the given list. The file's
/// order is preserved through `pos`, because `assignees: [a, b]` and
/// `[b, a]` are different files even though they are the same set. Table and
/// column names come from this file, never from data.
fn replace_set(
    tx: &rusqlite::Connection,
    table: &str,
    col: &str,
    id: &str,
    values: &[String],
) -> Result<(), IndexError> {
    tx.execute(
        &format!("DELETE FROM {table} WHERE issue_id = ?1"),
        params![id],
    )?;
    let mut stmt = tx.prepare(&format!(
        "INSERT OR IGNORE INTO {table} (issue_id, pos, {col}) VALUES (?1, ?2, ?3)"
    ))?;
    for (pos, v) in values.iter().enumerate() {
        stmt.execute(params![id, pos as i64, v])?;
    }
    Ok(())
}

/// Adapt the query compiler's parameter values to rusqlite's binder. Owned
/// Vec because `params_from_iter` borrows the iterator it is given.
fn bindable(params: &[SqlVal]) -> Vec<rusqlite::types::Value> {
    params
        .iter()
        .map(|p| match p {
            SqlVal::Text(s) => rusqlite::types::Value::Text(s.clone()),
            SqlVal::Real(f) => rusqlite::types::Value::Real(*f),
            SqlVal::Int(i) => rusqlite::types::Value::Integer(*i),
        })
        .collect()
}

/// Column bundle shared by the two read shapes.
struct IssueCols {
    path: String,
    blob_sha: String,
    title: String,
    kind: String,
    status: String,
    priority: Option<String>,
    reporter: Option<String>,
    epic: Option<String>,
    estimate: Option<i64>,
    sprint: Option<String>,
    due: Option<String>,
    start: Option<String>,
    lane: Option<String>,
    claimed_by: Option<String>,
    claimed_at: Option<String>,
    created: String,
    updated: String,
    body: String,
    /// Selected last in every read shape. `None` = unassigned (ADR 0007).
    number: Option<u32>,
    /// After `number`, so no earlier column moves (ADR 0024).
    env: Option<String>,
    /// The entry as written (ADR 0041).
    ai_context: Option<String>,
}

/// The name lists an issue belongs to, read from their side tables: its
/// flows (ADR 0019) and the scenarios it needs and proves (ADR 0024).
struct Memberships {
    flows: Vec<String>,
    needs: Vec<String>,
    proves: Vec<String>,
}

/// Row mapper when `path` is the first selected column.
fn issue_columns(r: &rusqlite::Row<'_>) -> rusqlite::Result<IssueCols> {
    Ok(IssueCols {
        path: r.get(0)?,
        blob_sha: r.get(1)?,
        title: r.get(2)?,
        kind: r.get(3)?,
        status: r.get(4)?,
        priority: r.get(5)?,
        reporter: r.get(6)?,
        epic: r.get(7)?,
        estimate: r.get(8)?,
        sprint: r.get(9)?,
        due: r.get(10)?,
        start: r.get(11)?,
        lane: r.get(12)?,
        claimed_by: r.get(13)?,
        claimed_at: r.get(14)?,
        created: r.get(15)?,
        updated: r.get(16)?,
        body: r.get(17)?,
        number: r.get::<_, Option<i64>>(18)?.map(|n| n as u32),
        env: r.get(19)?,
        ai_context: r.get(20)?,
    })
}

/// Row mapper when an extra `id` column sits in front (the list shape).
fn issue_columns_from_offset(r: &rusqlite::Row<'_>) -> IssueCols {
    issue_columns_with_skip(r, 1)
}

fn issue_columns_with_skip(r: &rusqlite::Row<'_>, n: usize) -> IssueCols {
    let get = |i: usize| -> rusqlite::Result<String> { r.get(n + i) };
    let get_opt = |i: usize| -> rusqlite::Result<Option<String>> { r.get(n + i) };
    IssueCols {
        path: get(0).unwrap_or_default(),
        blob_sha: get(1).unwrap_or_default(),
        title: get(2).unwrap_or_default(),
        kind: get(3).unwrap_or_default(),
        status: get(4).unwrap_or_default(),
        priority: get_opt(5).unwrap_or(None),
        reporter: get_opt(6).unwrap_or(None),
        epic: get_opt(7).unwrap_or(None),
        estimate: r.get(n + 8).unwrap_or(None),
        sprint: get_opt(9).unwrap_or(None),
        due: get_opt(10).unwrap_or(None),
        start: get_opt(11).unwrap_or(None),
        lane: get_opt(12).unwrap_or(None),
        claimed_by: get_opt(13).unwrap_or(None),
        claimed_at: get_opt(14).unwrap_or(None),
        created: get(15).unwrap_or_default(),
        updated: get(16).unwrap_or_default(),
        body: get(17).unwrap_or_default(),
        number: r
            .get::<_, Option<i64>>(n + 18)
            .unwrap_or(None)
            .map(|n| n as u32),
        env: get_opt(19).unwrap_or(None),
        ai_context: get_opt(20).unwrap_or(None),
    }
}

/// Rebuild the typed aggregate from stored text. Every parse failure means
/// the index and the files disagree — which is a rebuild situation, not a
/// situation to paper over with a default.
fn hydrate(
    id: &IssueId,
    cols: IssueCols,
    assignees: Vec<String>,
    labels: Vec<String>,
    blocked_by: Vec<String>,
    fed_by: Vec<String>,
    member: Memberships,
) -> Result<IndexedIssue, IndexError> {
    let corrupt =
        |field: &str, raw: &str| IndexError::Corrupt(format!("field `{field}` holds `{raw}`"));
    let blocked_by = blocked_by
        .iter()
        .map(|b| {
            IssueId::parse(b).map_err(|e| IndexError::Corrupt(format!("field `blocked_by`: {e}")))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let fed_by = fed_by
        .iter()
        .map(|b| IssueId::parse(b).map_err(|e| IndexError::Corrupt(format!("field `fed_by`: {e}"))))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(IndexedIssue {
        issue: Issue {
            id: *id,
            number: cols.number,
            title: cols.title,
            kind: dit_model::IssueKind::parse(&cols.kind)
                .ok_or_else(|| corrupt("type", &cols.kind))?,
            status: cols.status,
            priority: match cols.priority.as_deref() {
                None => None,
                Some(p) => {
                    Some(dit_model::Priority::parse(p).ok_or_else(|| corrupt("priority", p))?)
                }
            },
            reporter: cols.reporter,
            assignees,
            labels,
            epic: match cols.epic.as_deref() {
                None => None,
                Some(e) => Some(
                    IssueId::parse(e)
                        .map_err(|e| IndexError::Corrupt(format!("field `epic`: {e}")))?,
                ),
            },
            estimate: cols.estimate.map(|e| e as u32),
            sprint: cols.sprint,
            created: cols.created,
            updated: cols.updated,
            due: cols.due,
            start: cols.start,
            blocked_by,
            fed_by,
            lane: cols.lane,
            flows: member.flows,
            claimed_by: cols.claimed_by,
            claimed_at: cols.claimed_at,
            ai_context: cols.ai_context,
            body: cols.body,
            needs_scenarios: member.needs,
            proves: member.proves,
            env: cols.env,
        },
        path: cols.path,
        blob_sha: cols.blob_sha,
    })
}

/// What an issue links to: the wiki links of its body, then the pages its AI
/// context starts from. A page the body names already, in either spelling, is
/// one link.
fn issue_links(issue: &Issue) -> Vec<String> {
    let mut links = dit_parse::wiki_links(&issue.body);
    if let AiContextRead::Present { context, .. } =
        dit_parse::read_ai_context_entry(issue.ai_context.as_deref())
    {
        for page in context.docs().iter().map(dit_model::DocPath::as_str) {
            let stem = page.strip_suffix(".md").unwrap_or(page);
            if !links.iter().any(|l| l == page || l == stem) {
                links.push(page.to_owned());
            }
        }
    }
    links
}

impl Index {
    /// Insert or replace one issue row, keeping the side tables and the
    /// full-text index in step. Only called after the file exists in a
    /// commit — the index mirrors, it does not originate.
    pub fn upsert_issue(
        &mut self,
        issue: &Issue,
        path: &str,
        blob_sha: &str,
    ) -> Result<(), IndexError> {
        let tx = Write::begin(&self.conn)?;
        // Delete-then-insert rather than an upsert clause: the interaction
        // between `ON CONFLICT DO UPDATE` and update triggers has varied
        // across SQLite releases, and every path here must fire the FTS
        // triggers identically.
        tx.execute(
            "DELETE FROM issues WHERE id = ?1",
            params![issue.id.as_str()],
        )?;
        tx.execute(
            "INSERT INTO issues (id, number, path, blob_sha, short_ref, title, type, status, \
             priority, reporter, epic, estimate, sprint, due, start, lane, claimed_by, claimed_at, \
             created, updated, body, env, ai_context) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23)",
            params![
                issue.id.as_str(),
                issue.number,
                path,
                blob_sha,
                issue.id.short_ref().as_str(),
                issue.title,
                issue.kind.as_str(),
                issue.status,
                issue.priority.map(|p| p.as_str()),
                issue.reporter,
                issue.epic.map(|e| e.as_str().to_owned()),
                issue.estimate,
                issue.sprint,
                issue.due,
                issue.start,
                issue.lane,
                issue.claimed_by,
                issue.claimed_at,
                issue.created,
                issue.updated,
                issue.body,
                issue.env,
                issue.ai_context,
            ],
        )?;
        replace_set(
            &tx,
            "issue_assignees",
            "alias",
            issue.id.as_str(),
            &issue.assignees,
        )?;
        replace_set(
            &tx,
            "issue_labels",
            "label",
            issue.id.as_str(),
            &issue.labels,
        )?;
        let blockers: Vec<String> = issue
            .blocked_by
            .iter()
            .map(|b| b.as_str().to_owned())
            .collect();
        replace_set(
            &tx,
            "issue_blocked_by",
            "blocked_by_id",
            issue.id.as_str(),
            &blockers,
        )?;
        let feeders: Vec<String> = issue.fed_by.iter().map(|b| b.as_str().to_owned()).collect();
        replace_set(
            &tx,
            "issue_fed_by",
            "fed_by_id",
            issue.id.as_str(),
            &feeders,
        )?;
        replace_set(&tx, "issue_flows", "flow", issue.id.as_str(), &issue.flows)?;
        replace_set(
            &tx,
            "issue_needs_scenarios",
            "scenario",
            issue.id.as_str(),
            &issue.needs_scenarios,
        )?;
        replace_set(
            &tx,
            "issue_proves",
            "scenario",
            issue.id.as_str(),
            &issue.proves,
        )?;
        crate::links::replace_links(
            &tx,
            dit_model::LinkSource::Issue,
            issue.id.as_str(),
            Some(issue.id.as_str()),
            &issue_links(issue),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Drop an issue entirely — the file is gone from the repo.
    pub fn remove_issue(&mut self, id: &IssueId) -> Result<(), IndexError> {
        let tx = Write::begin(&self.conn)?;
        tx.execute("DELETE FROM issues WHERE id = ?1", params![id.as_str()])?;
        tx.execute(
            "DELETE FROM issue_assignees WHERE issue_id = ?1",
            params![id.as_str()],
        )?;
        tx.execute(
            "DELETE FROM issue_labels WHERE issue_id = ?1",
            params![id.as_str()],
        )?;
        tx.execute(
            "DELETE FROM issue_blocked_by WHERE issue_id = ?1",
            params![id.as_str()],
        )?;
        tx.execute(
            "DELETE FROM issue_fed_by WHERE issue_id = ?1",
            params![id.as_str()],
        )?;
        tx.execute(
            "DELETE FROM issue_flows WHERE issue_id = ?1",
            params![id.as_str()],
        )?;
        tx.execute(
            "DELETE FROM issue_needs_scenarios WHERE issue_id = ?1",
            params![id.as_str()],
        )?;
        tx.execute(
            "DELETE FROM issue_proves WHERE issue_id = ?1",
            params![id.as_str()],
        )?;
        tx.execute(
            "DELETE FROM comments WHERE issue_id = ?1",
            params![id.as_str()],
        )?;
        tx.execute(
            "DELETE FROM links WHERE source_kind = 'issue' AND source = ?1",
            params![id.as_str()],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// How many distinct commits have touched each issue, by id. Derived
    /// from the recorded field events — the same walk the history layer
    /// already does — so the diagram can mark which nodes have real work
    /// behind them without anyone authoring a link (ADR 0021).
    pub fn commit_counts(&self) -> Result<std::collections::HashMap<String, usize>, IndexError> {
        let mut stmt = self.conn.prepare(
            "SELECT issue_id, COUNT(DISTINCT commit_sha) FROM field_events GROUP BY issue_id",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        let mut out = std::collections::HashMap::new();
        for row in rows {
            let (id, count) = row?;
            out.insert(id, count as usize);
        }
        Ok(out)
    }

    /// One issue by id.
    pub fn get_issue(&self, id: &IssueId) -> Result<Option<IndexedIssue>, IndexError> {
        let Some(cols) = self
            .conn
            .query_row(
                &format!("SELECT {ISSUE_SELECT} FROM issues WHERE id = ?1"),
                params![id.as_str()],
                issue_columns,
            )
            .optional()?
        else {
            return Ok(None);
        };
        let assignees = self.set_for("issue_assignees", "alias", id)?;
        let labels = self.set_for("issue_labels", "label", id)?;
        let blocked_by = self.set_for("issue_blocked_by", "blocked_by_id", id)?;
        let fed_by = self.set_for("issue_fed_by", "fed_by_id", id)?;
        let member = Memberships {
            flows: self.set_for("issue_flows", "flow", id)?,
            needs: self.set_for("issue_needs_scenarios", "scenario", id)?,
            proves: self.set_for("issue_proves", "scenario", id)?,
        };
        Ok(Some(hydrate(
            id, cols, assignees, labels, blocked_by, fed_by, member,
        )?))
    }

    /// Every issue matching a compiled DQL query. Reads never touch the
    /// filesystem — this method is the whole read path.
    pub fn list_issues(&self, compiled: &Compiled) -> Result<Vec<IndexedIssue>, IndexError> {
        self.issues_matching(compiled, Some(compiled.limit.unwrap_or(DEFAULT_LIMIT)), 0)
    }

    /// Every issue in the workspace, unpaged. What a person reads is a page
    /// ([`DEFAULT_LIMIT`]); what a derivation reads — a flow, a lane, the
    /// generated index, readiness — must be the whole set, or it silently
    /// leaves out every issue past the page.
    pub fn all_issues(&self) -> Result<Vec<IndexedIssue>, IndexError> {
        let everything = dit_query::compile_str("", None, time::OffsetDateTime::now_utc())
            .map_err(|e| IndexError::Corrupt(format!("the empty query did not compile: {e}")))?;
        self.issues_matching(&everything, None, 0)
    }

    /// How many issues the query matches — every match, whatever page or
    /// `LIMIT` a listing of them would stop at.
    pub fn count_issues(&self, compiled: &Compiled) -> Result<usize, IndexError> {
        let sql = format!("SELECT COUNT(*) FROM issues WHERE {}", compiled.where_sql);
        let binds = bindable(&compiled.params);
        let n: i64 = self
            .conn
            .query_row(&sql, rusqlite::params_from_iter(binds.iter()), |r| r.get(0))?;
        Ok(n.max(0) as usize)
    }

    /// One page of the query's matches, `limit` long from `offset`, in the
    /// same order as the whole listing — so pages laid end to end are it.
    pub fn issues_page(
        &self,
        compiled: &Compiled,
        offset: u32,
        limit: u32,
    ) -> Result<Vec<IndexedIssue>, IndexError> {
        self.issues_matching(compiled, Some(limit), offset)
    }

    fn issues_matching(
        &self,
        compiled: &Compiled,
        limit: Option<u32>,
        offset: u32,
    ) -> Result<Vec<IndexedIssue>, IndexError> {
        let mut sql = format!(
            "SELECT id, {ISSUE_SELECT} FROM issues WHERE {}",
            compiled.where_sql
        );
        if compiled.order_sql.is_empty() {
            // A stable default: newest first, id as the tiebreaker.
            sql.push_str(" ORDER BY issues.created DESC, issues.id");
        } else {
            sql.push_str(" ORDER BY ");
            sql.push_str(&compiled.order_sql);
            // The tiebreaker keeps pages deterministic when the ordered
            // column holds equal values.
            sql.push_str(", issues.id");
        }
        // SQLite takes OFFSET only after a LIMIT; -1 is its "no limit".
        match (limit, offset) {
            (Some(limit), 0) => sql.push_str(&format!(" LIMIT {limit}")),
            (Some(limit), offset) => sql.push_str(&format!(" LIMIT {limit} OFFSET {offset}")),
            (None, 0) => {}
            (None, offset) => sql.push_str(&format!(" LIMIT -1 OFFSET {offset}")),
        }

        let mut stmt = self.conn.prepare(&sql)?;
        let binds = bindable(&compiled.params);
        let rows = stmt.query_map(rusqlite::params_from_iter(binds.iter()), |r| {
            Ok((r.get::<_, String>(0)?, issue_columns_from_offset(r)))
        })?;

        let mut found = Vec::new();
        for row in rows {
            let (id_str, cols) = row?;
            let id = IssueId::parse(&id_str)
                .map_err(|e| IndexError::Corrupt(format!("issue id `{id_str}`: {e}")))?;
            let assignees = self.set_for("issue_assignees", "alias", &id)?;
            let labels = self.set_for("issue_labels", "label", &id)?;
            let blocked_by = self.set_for("issue_blocked_by", "blocked_by_id", &id)?;
            let fed_by = self.set_for("issue_fed_by", "fed_by_id", &id)?;
            let member = Memberships {
                flows: self.set_for("issue_flows", "flow", &id)?,
                needs: self.set_for("issue_needs_scenarios", "scenario", &id)?,
                proves: self.set_for("issue_proves", "scenario", &id)?,
            };
            found.push(hydrate(
                &id, cols, assignees, labels, blocked_by, fed_by, member,
            )?);
        }
        Ok(found)
    }

    /// Convenience for callers holding a parsed DQL query: parse → compile →
    /// list, with the same injected user and clock the query compiler needs.
    pub fn search(
        &self,
        query: &Query,
        me: Option<&str>,
        now: OffsetDateTime,
    ) -> Result<Vec<IndexedIssue>, IndexError> {
        let compiled = compile(query, me, now)
            .map_err(|e| IndexError::Corrupt(format!("query rejected: {e}")))?;
        self.list_issues(&compiled)
    }

    /// The highest indexed `number:`. A view of the cache: a new number is
    /// never allocated from it (see `Store::highest_issue_number`).
    pub fn max_number(&self) -> Result<Option<u32>, IndexError> {
        let max = self
            .conn
            .query_row("SELECT MAX(number) FROM issues", [], |r| {
                r.get::<_, Option<i64>>(0)
            })?;
        Ok(max.map(|m| m as u32))
    }

    /// How many indexed issues carry no `number` — the backfillable set
    /// (ADR 0009). What `dit doctor` counts before suggesting `dit renumber`.
    pub fn unnumbered_count(&self) -> Result<usize, IndexError> {
        let n = self.conn.query_row(
            "SELECT COUNT(*) FROM issues WHERE number IS NULL",
            [],
            |r| r.get::<_, i64>(0),
        )?;
        Ok(n as usize)
    }

    /// Issues holding a given `#number`. 0 or 1 entries in a healthy
    /// workspace; more than one is the duplicate `dit doctor` reports.
    pub fn issues_with_number(&self, number: u32) -> Result<Vec<IndexedIssue>, IndexError> {
        let ids: Vec<String> = {
            let mut stmt = self
                .conn
                .prepare("SELECT id FROM issues WHERE number = ?1 ORDER BY id")?;
            let rows = stmt.query_map(params![i64::from(number)], |r| r.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        ids.iter()
            .map(|id_str| {
                let id = IssueId::parse(id_str)
                    .map_err(|e| IndexError::Corrupt(format!("issue id `{id_str}`: {e}")))?;
                self.get_issue(&id)?
                    .ok_or_else(|| IndexError::Corrupt(format!("issue `{id_str}` vanished")))
            })
            .collect()
    }

    /// Every number held by more than one issue, with the holders' ids —
    /// the raw material for `dit doctor`'s duplicate-number diagnostic.
    pub fn duplicate_numbers(&self) -> Result<Vec<(u32, Vec<String>)>, IndexError> {
        let mut stmt = self.conn.prepare(
            "SELECT number, id FROM issues WHERE number IS NOT NULL AND number IN \
             (SELECT number FROM issues WHERE number IS NOT NULL \
              GROUP BY number HAVING COUNT(*) > 1) ORDER BY number, id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, i64>(0)? as u32, r.get::<_, String>(1)?))
        })?;
        let mut out: Vec<(u32, Vec<String>)> = Vec::new();
        for row in rows {
            let (number, id) = row?;
            match out.last_mut() {
                Some((n, holders)) if *n == number => holders.push(id),
                _ => out.push((number, vec![id])),
            }
        }
        Ok(out)
    }

    fn set_for(&self, table: &str, col: &str, id: &IssueId) -> Result<Vec<String>, IndexError> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {col} FROM {table} WHERE issue_id = ?1 ORDER BY pos"
        ))?;
        let values = stmt
            .query_map(params![id.as_str()], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(values)
    }

    /// Every indexed (id, path, blob) — what an incremental sync diffs
    /// against the current commit.
    pub fn all_blobs(&self) -> Result<Vec<(String, String, String)>, IndexError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, path, blob_sha FROM issues ORDER BY path")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(IndexError::Db)
    }
}
