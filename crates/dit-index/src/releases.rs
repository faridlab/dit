//! Release plans (DESIGN.md §15.2): one row per release folder.

use dit_model::{IssueId, Release, ReleaseStatus};
use rusqlite::{params, OptionalExtension, TransactionBehavior};

use crate::{Index, IndexError};

/// A release plan as stored (DESIGN.md §15.2), plus where its file lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedRelease {
    pub release: Release,
    pub path: String,
}

/// The `releases` row, before the includes are joined in.
struct ReleaseCols {
    version: String,
    path: String,
    status: String,
    target_ref: Option<String>,
    repo: Option<String>,
    target: Option<String>,
}

fn release_columns(r: &rusqlite::Row<'_>) -> rusqlite::Result<ReleaseCols> {
    Ok(ReleaseCols {
        version: r.get(0)?,
        path: r.get(1)?,
        status: r.get(2)?,
        target_ref: r.get(3)?,
        repo: r.get(4)?,
        target: r.get(5)?,
    })
}

impl Index {
    /// Insert or replace one release plan, keeping `release_includes` in
    /// step. Like issues: only called after the file exists in a commit.
    pub fn upsert_release(&mut self, release: &Release, path: &str) -> Result<(), IndexError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM releases WHERE version = ?1",
            params![release.version],
        )?;
        tx.execute(
            "INSERT INTO releases (version, path, status, target_ref, repo, target) \
             VALUES (?1,?2,?3,?4,?5,?6)",
            params![
                release.version,
                path,
                release.status.as_str(),
                release.target_ref,
                release.repo,
                release.target,
            ],
        )?;
        tx.execute(
            "DELETE FROM release_includes WHERE version = ?1",
            params![release.version],
        )?;
        {
            let mut stmt = tx.prepare(
                "INSERT OR IGNORE INTO release_includes (version, pos, issue_id) VALUES (?1, ?2, ?3)",
            )?;
            for (pos, id) in release.includes.iter().enumerate() {
                stmt.execute(params![release.version, pos as i64, id.as_str()])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Drop a release entirely — the plan file is gone from the repo.
    pub fn remove_release(&mut self, version: &str) -> Result<(), IndexError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM releases WHERE version = ?1", params![version])?;
        tx.execute(
            "DELETE FROM release_includes WHERE version = ?1",
            params![version],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// One release plan by version.
    pub fn release(&self, version: &str) -> Result<Option<IndexedRelease>, IndexError> {
        let Some(cols) = self
            .conn
            .query_row(
                "SELECT version, path, status, target_ref, repo, target FROM releases \
                 WHERE version = ?1",
                params![version],
                release_columns,
            )
            .optional()?
        else {
            return Ok(None);
        };
        Ok(Some(self.hydrate_release(cols)?))
    }

    /// Every release plan: dated ones first, soonest first, then the undated
    /// ones by version — the order a roadmap draws them in.
    pub fn releases(&self) -> Result<Vec<IndexedRelease>, IndexError> {
        let rows: Vec<ReleaseCols> = {
            let mut stmt = self.conn.prepare(
                "SELECT version, path, status, target_ref, repo, target FROM releases \
                 ORDER BY target IS NULL, target, version",
            )?;
            let rows = stmt.query_map([], release_columns)?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        rows.into_iter()
            .map(|cols| self.hydrate_release(cols))
            .collect()
    }

    fn hydrate_release(&self, cols: ReleaseCols) -> Result<IndexedRelease, IndexError> {
        let status = ReleaseStatus::parse(&cols.status).ok_or_else(|| {
            IndexError::Corrupt(format!("field `status` holds `{}`", cols.status))
        })?;
        let includes = {
            let mut stmt = self
                .conn
                .prepare("SELECT issue_id FROM release_includes WHERE version = ?1 ORDER BY pos")?;
            let ids = stmt
                .query_map(params![cols.version], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            ids.iter()
                .map(|id| {
                    IssueId::parse(id)
                        .map_err(|e| IndexError::Corrupt(format!("field `includes`: {e}")))
                })
                .collect::<Result<Vec<_>, _>>()?
        };
        Ok(IndexedRelease {
            release: Release {
                version: cols.version,
                status,
                target_ref: cols.target_ref,
                repo: cols.repo,
                target: cols.target,
                includes,
            },
            path: cols.path,
        })
    }
}
