//! Authored flow shapes (ADR 0020): the `dit-flow` fences found in doc
//! pages, one row per flow.

use rusqlite::{params, OptionalExtension};

use crate::{Index, IndexError};

/// One flow's authored shape as the index holds it: the fence's own bytes,
/// where they were found, and why they could not be used if they could not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredFlowShape {
    pub flow: String,
    pub path: String,
    pub line: usize,
    pub shape: String,
    pub problem: Option<String>,
}

impl Index {
    /// Record one flow's authored shape, or the reason its fence could not
    /// be read. The first fence for a flow wins: a second one is a warning,
    /// not a merge, because two shapes for one diagram have no defined
    /// resolution and guessing would be worse than saying so.
    pub fn upsert_flow_shape(
        &mut self,
        flow: &str,
        path: &str,
        line: usize,
        shape: &str,
        problem: Option<&str>,
    ) -> Result<bool, IndexError> {
        let taken: Option<String> = self
            .conn
            .query_row(
                "SELECT path FROM flow_shapes WHERE flow = ?1",
                params![flow],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(taken) = taken {
            if taken != path {
                return Ok(false);
            }
        }
        self.conn.execute(
            "INSERT OR REPLACE INTO flow_shapes (flow, path, line, shape, problem) \
             VALUES (?1,?2,?3,?4,?5)",
            params![flow, path, line as i64, shape, problem],
        )?;
        Ok(true)
    }

    /// Forget every shape, ahead of a rebuild.
    pub fn clear_flow_shapes(&mut self) -> Result<(), IndexError> {
        self.conn.execute("DELETE FROM flow_shapes", [])?;
        Ok(())
    }

    /// Forget the shapes one document declared — what a document being
    /// edited or deleted means, before its current fences are re-read.
    pub fn clear_flow_shapes_at(&mut self, path: &str) -> Result<(), IndexError> {
        self.conn
            .execute("DELETE FROM flow_shapes WHERE path = ?1", params![path])?;
        Ok(())
    }

    /// One flow's stored shape: the fence's text, where it came from, and
    /// the problem if it did not parse.
    pub fn flow_shape(&self, flow: &str) -> Result<Option<StoredFlowShape>, IndexError> {
        Ok(self
            .conn
            .query_row(
                "SELECT flow, path, line, shape, problem FROM flow_shapes WHERE flow = ?1",
                params![flow],
                |r| {
                    Ok(StoredFlowShape {
                        flow: r.get(0)?,
                        path: r.get(1)?,
                        line: r.get::<_, i64>(2)? as usize,
                        shape: r.get(3)?,
                        problem: r.get(4)?,
                    })
                },
            )
            .optional()?)
    }
}
