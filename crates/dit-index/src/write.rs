//! The one way an index method groups its statements.

use std::ops::Deref;

use rusqlite::Connection;

/// A group of writes that lands whole or not at all. On its own it is an
/// immediate transaction — a writer takes the lock when it begins, and so
/// waits its turn. Inside [`crate::Index::begin`] it is a savepoint, part of
/// the larger transaction.
pub(crate) struct Write<'c> {
    conn: &'c Connection,
    nested: bool,
    done: bool,
}

impl<'c> Write<'c> {
    pub(crate) fn begin(conn: &'c Connection) -> rusqlite::Result<Self> {
        let nested = !conn.is_autocommit();
        conn.execute_batch(if nested {
            "SAVEPOINT part"
        } else {
            "BEGIN IMMEDIATE"
        })?;
        Ok(Write {
            conn,
            nested,
            done: false,
        })
    }

    pub(crate) fn commit(mut self) -> rusqlite::Result<()> {
        self.conn.execute_batch(if self.nested {
            "RELEASE part"
        } else {
            "COMMIT"
        })?;
        self.done = true;
        Ok(())
    }
}

impl Deref for Write<'_> {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        self.conn
    }
}

impl Drop for Write<'_> {
    fn drop(&mut self) {
        if !self.done {
            let undo = if self.nested {
                "ROLLBACK TO part; RELEASE part"
            } else {
                "ROLLBACK"
            };
            // A failed statement may already have ended the transaction.
            let _ = self.conn.execute_batch(undo);
        }
    }
}
