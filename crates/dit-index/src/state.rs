//! The index's own bookkeeping: watermarks (how far each pass has read),
//! the files that would not parse, and the full-text index's health.

use rusqlite::{params, OptionalExtension};

use crate::{Index, IndexError};

impl Index {
    pub fn watermark(&self, key: &str) -> Result<Option<String>, IndexError> {
        Ok(self
            .conn
            .query_row(
                "SELECT value FROM state WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn set_watermark(&mut self, key: &str, value: &str) -> Result<(), IndexError> {
        self.conn.execute(
            "INSERT INTO state (key, value) VALUES (?1, ?2) \
             ON CONFLICT(key) DO UPDATE SET value = ?2",
            params![key, value],
        )?;
        Ok(())
    }

    /// The files the last state rebuild could not read, as `(path, reason)`.
    /// Kept beside the watermarks: a rebuild replaces the list, so it always
    /// describes HEAD.
    pub fn unreadable(&self) -> Result<Vec<(String, String)>, IndexError> {
        let text = self.watermark("unreadable")?.unwrap_or_default();
        Ok(text
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .map(|(path, reason)| (path.to_owned(), reason.to_owned()))
            .collect())
    }

    pub fn set_unreadable(&mut self, files: &[(String, String)]) -> Result<(), IndexError> {
        // One file per line, path and reason split by a tab; a reason's own
        // line breaks and tabs become spaces so the shape holds.
        let text: String = files
            .iter()
            .map(|(path, reason)| format!("{path}\t{}\n", reason.replace(['\n', '\r', '\t'], " ")))
            .collect();
        self.set_watermark("unreadable", &text)
    }

    /// True when the full-text index agrees with the issues table. External-
    /// content FTS drifts silently, so the check is worth its milliseconds.
    pub fn fts_integrity_ok(&self) -> bool {
        self.conn
            .execute_batch("INSERT INTO issues_fts(issues_fts) VALUES ('integrity-check');")
            .is_ok()
    }
}
