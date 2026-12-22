//! The disposable SQLite index: everything the read path needs, and nothing
//! that cannot be rebuilt from the files.
//!
//! The division of labor is strict. Files in git are the source of truth;
//! this database is a cache that happens to speak SQL. Writes arrive here
//! only after the corresponding files are committed — the index is updated to
//! *match* reality, never to record it. Delete `index.sqlite` and the worst
//! outcome is a rebuild.
//!
//! Consequences visible in the code below:
//! - FTS stays in sync through SQL triggers, not Rust bookkeeping — an
//!   external-content FTS table drifts *silently* if any write path forgets
//!   the delete-then-insert dance, and a cache that lies is worse than no
//!   cache.
//! - `field_events` rows are ordered by `seq`, a position in the commit
//!   graph. Ordering by timestamp would contradict itself on every merge
//!   commit, which carries several dates at once.
//! - Backfills are idempotent through a uniqueness key that includes
//!   `parent_sha`, with `''` — not NULL — for "no parent", because NULL
//!   values slip past SQLite's uniqueness check and double the history on a
//!   second run.

use std::path::Path;

use rusqlite::Connection;

use crate::schema::{INDEX_VERSION, SCHEMA};

// One module per table family, each adding its own `impl Index`. This file
// keeps the connection, opening and wiping it, and the row encodings the
// families share.
mod code;
mod comments;
mod events;
mod flows;
mod issues;
mod links;
mod morse;
mod relations;
mod releases;
mod schema;
mod state;
mod write;

pub use code::{
    CodeImporter, KotlinReferences, NamedImport, StoredCodeCall, StoredCodeImport, StoredCodeMap,
    StoredCodeSymbol, StoredMapEntry,
};
pub use comments::WorkspaceComment;
pub use flows::StoredFlowShape;
pub use issues::{IndexedIssue, DEFAULT_LIMIT};
pub use links::StoredLink;
pub use morse::{StoredMorseProof, StoredMorseRun, StoredMorseScenario, StoredMorseSpec};
pub use relations::DependencyEdge;
pub use releases::IndexedRelease;
use write::Write;

#[derive(Debug, thiserror::Error)]
pub enum IndexError {
    #[error("index database: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("the index holds a value that no longer parses: {0}")]
    Corrupt(String),
}

/// One record per line, fields tab-separated — the shape `morse_runs`
/// already stores its steps in. A tab or newline inside a field would split
/// it, so both are flattened to a space first.
fn lines(records: impl Iterator<Item = Vec<String>>) -> String {
    records
        .map(|fields| {
            fields
                .iter()
                .map(|f| f.replace(['\t', '\n', '\r'], " "))
                .collect::<Vec<_>>()
                .join("\t")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn split_lines(text: &str) -> Vec<Vec<String>> {
    text.lines()
        .filter(|l| !l.is_empty())
        .map(|l| l.split('\t').map(str::to_owned).collect())
        .collect()
}

fn flag(on: bool) -> String {
    if on { "1" } else { "0" }.to_owned()
}

/// Debug shows the connection's path only — a full dump of a Connection
/// would say nothing useful and would grow with every SQLite internal field.
impl std::fmt::Debug for Index {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Index")
            .field("path", &self.conn.path())
            .finish()
    }
}

pub struct Index {
    conn: Connection,
}

impl Index {
    /// Open (creating if needed) the index file at `path`. The parent
    /// directory is created too — `.dit-cache/` may not exist on first run.
    pub fn open(path: &Path) -> Result<Index, IndexError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| IndexError::Corrupt(format!("cannot create index directory: {e}")))?;
        }
        Index::init(Connection::open(path)?)
    }

    /// An in-memory index — tests, and any caller that wants a throwaway.
    pub fn in_memory() -> Result<Index, IndexError> {
        Index::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Index, IndexError> {
        // WAL lets the server read while a write is in flight; NORMAL sync is
        // the documented pairing for WAL, and this file is a rebuildable
        // cache, so extra durability spending buys nothing.
        // The busy timeout first: every statement after it — the pragmas
        // included — waits for another process's lock instead of failing.
        // Long, because a rebuild of a large workspace holds the write lock
        // for a minute, and a writer that gives up leaves its own write out
        // of the index.
        conn.pragma_update(None, "busy_timeout", 120_000)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        // A stamp can lie: a binary that adopted an old table and stamped it
        // current (the pre-probe guard) leaves version == INDEX_VERSION over
        // a stale shape. Probe the one column every schema bump so far has
        // touched, so the check is over what the table IS, not what a
        // previous writer claimed. `prepare`, not `query_row`: compiling the
        // statement fails exactly when the table or column is absent, while
        // an executed probe would also fail on an empty (healthy) table.
        let stale_shape = conn.prepare("SELECT number FROM issues").is_err();
        if version != INDEX_VERSION || stale_shape {
            // A cache this binary did not write: older (pre-`number`), from
            // before version stamps existed at all (version 0 with tables),
            // falsely stamped, or newer (a binary we cannot out-guess). Drop
            // everything and let the caller reindex from git — cheaper and
            // safer than ALTER TABLE on a file whose whole reason to exist is
            // being rebuildable. On a fresh database the drops are no-ops.
            conn.execute_batch(
                "DROP TABLE IF EXISTS issues_fts;
                 DROP TABLE IF EXISTS issue_assignees;
                 DROP TABLE IF EXISTS issue_labels;
                 DROP TABLE IF EXISTS issue_blocked_by;
                 DROP TABLE IF EXISTS issue_fed_by;
                 DROP TABLE IF EXISTS releases;
                 DROP TABLE IF EXISTS release_includes;
                 DROP TABLE IF EXISTS comments;
                 DROP TABLE IF EXISTS field_events;
                 DROP TABLE IF EXISTS state;
                 DROP TABLE IF EXISTS morse_specs;
                 DROP TABLE IF EXISTS morse_operations;
                 DROP TABLE IF EXISTS morse_scenarios;
                 DROP TABLE IF EXISTS morse_runs;
                 DROP TABLE IF EXISTS morse_proofs;
                 DROP TABLE IF EXISTS issue_flows;
                 DROP TABLE IF EXISTS issue_needs_scenarios;
                 DROP TABLE IF EXISTS issue_proves;
                 DROP TABLE IF EXISTS code_files;
                 DROP TABLE IF EXISTS code_symbols;
                 DROP TABLE IF EXISTS code_imports;
                 DROP TABLE IF EXISTS code_calls;
                 DROP TABLE IF EXISTS code_relations;
                 DROP TABLE IF EXISTS code_maps;
                 DROP TABLE IF EXISTS code_map_entries;
                 DROP TABLE IF EXISTS code_strings;
                 DROP TABLE IF EXISTS code_consts;
                 DROP TABLE IF EXISTS code_type_refs;
                 DROP TABLE IF EXISTS code_blob_cache;
                 DROP TABLE IF EXISTS links;
                 DROP TABLE IF EXISTS issues;",
            )?;
        }
        conn.execute_batch(SCHEMA)?;
        conn.pragma_update(None, "user_version", INDEX_VERSION)?;
        Ok(Index { conn })
    }

    // -- many writes as one ---------------------------------------------------

    /// Start collecting every following write into one transaction: other
    /// connections keep reading what was there until [`Index::commit`].
    /// Takes the write lock now, so it waits its turn instead of failing
    /// half way.
    pub fn begin(&mut self) -> Result<(), IndexError> {
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        Ok(())
    }

    /// Publish everything written since [`Index::begin`].
    pub fn commit(&mut self) -> Result<(), IndexError> {
        if let Err(e) = self.conn.execute_batch("COMMIT") {
            let _ = self.rollback();
            return Err(e.into());
        }
        Ok(())
    }

    /// Discard everything written since [`Index::begin`].
    pub fn rollback(&mut self) -> Result<(), IndexError> {
        self.conn.execute_batch("ROLLBACK")?;
        Ok(())
    }

    // -- the code map (ADR 0025) ----------------------------------------------

    /// Drop every stored fact (issues, comments, events, watermarks). The
    /// schema survives. Used when the index must be rebuilt from scratch —
    /// stale watermarks would silently skip half of that rebuild, so they go
    /// too.
    pub fn wipe(&mut self) -> Result<(), IndexError> {
        let tx = Write::begin(&self.conn)?;
        for table in [
            "issues",
            "issue_assignees",
            "issue_labels",
            "issue_blocked_by",
            "issue_fed_by",
            "releases",
            "release_includes",
            "comments",
            "links",
            "field_events",
            "state",
        ] {
            tx.execute(&format!("DELETE FROM {table}"), [])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Clear the current-state tables only — the issue/comment rows — while
    /// keeping the field history and the watermarks. A state rebuild reads
    /// the same commits either way, but the history walk is the expensive
    /// half and has nothing to gain from being redone.
    pub fn wipe_state(&mut self) -> Result<(), IndexError> {
        let tx = Write::begin(&self.conn)?;
        for table in [
            "issues",
            "issue_assignees",
            "issue_labels",
            "issue_blocked_by",
            "issue_fed_by",
            "releases",
            "release_includes",
            "comments",
            "links",
        ] {
            tx.execute(&format!("DELETE FROM {table}"), [])?;
        }
        tx.commit()?;
        Ok(())
    }

    // -- watermarks ----------------------------------------------------------
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
