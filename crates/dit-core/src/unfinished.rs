//! What a save was about to do, noted before it touches a file, so that
//! whoever writes next can finish a save that was killed halfway. Without it
//! the files stay behind as edits nobody made, and stop every sync.
//!
//! The note lies beside the write lock and is only read under it: a note
//! found there belongs to a writer that is gone. It holds what each file was
//! going to be, so a file somebody has changed since is not taken for it.

use std::path::{Path, PathBuf};

use dit_store::atomic;
use sha2::{Digest, Sha256};

use crate::{wait_for_git, Dit, DitError};

/// Stands for "the file goes" and for "no commit yet".
const NONE: &str = "-";

/// One save, as its note describes it.
#[derive(Debug, PartialEq)]
pub(crate) struct Unfinished {
    /// The commit the save was built on.
    base: Option<String>,
    author: String,
    message: String,
    /// Repo-relative paths, each with the hash of its new content; `None`
    /// for a file the save removes.
    files: Vec<(String, Option<String>)>,
}

impl Unfinished {
    pub(crate) fn new<'a>(
        base: Option<&str>,
        author: &str,
        message: &str,
        files: impl Iterator<Item = (String, Option<&'a [u8]>)>,
    ) -> Unfinished {
        Unfinished {
            base: base.map(str::to_owned),
            author: author.to_owned(),
            message: message.to_owned(),
            files: files
                .map(|(path, content)| (path, content.map(hash)))
                .collect(),
        }
    }

    /// The commit and the author (after a dash, as it may be empty), one line for each file, an empty line, the message.
    fn to_text(&self) -> String {
        let mut text = format!("{}\n-{}\n", or_none(&self.base), self.author);
        for (path, content) in &self.files {
            text.push_str(&format!("{} {path}\n", or_none(content)));
        }
        text.push('\n');
        text.push_str(&self.message);
        text
    }

    fn parse(text: &str) -> Option<Unfinished> {
        let (head, message) = text.split_once("\n\n")?;
        let mut lines = head.lines();
        let some = |field: &str| (field != NONE).then(|| field.to_owned());
        let base = some(lines.next()?);
        let author = lines.next()?.strip_prefix('-')?.to_owned();
        let files = lines
            .map(|line| line.split_once(' ').map(|(c, p)| (p.to_owned(), some(c))))
            .collect::<Option<Vec<_>>>()?;
        Some(Unfinished {
            base,
            author,
            message: message.to_owned(),
            files,
        })
    }

    /// The files that are as the save was going to leave them.
    fn done(&self, root: &Path) -> Vec<String> {
        self.files
            .iter()
            .filter(|(path, content)| {
                let there = std::fs::read(root.join(path)).ok();
                there.as_deref().map(hash) == *content
            })
            .map(|(path, _)| path.clone())
            .collect()
    }
}

fn or_none(field: &Option<String>) -> &str {
    field.as_deref().unwrap_or(NONE)
}

fn hash(content: &[u8]) -> String {
    Sha256::digest(content)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl Dit {
    fn note_path(&self) -> PathBuf {
        self.store.layout().write_lock().with_extension("save")
    }

    /// Note a save before its first file is written. Without the note a kill
    /// leaves the files uncommitted, which is no reason to refuse the save.
    pub(crate) fn note_save(&self, save: &Unfinished) {
        if let Err(e) = atomic::write_unsynced(&self.note_path(), &save.to_text()) {
            tracing::warn!("cannot note the save that starts now: {e}");
        }
    }

    /// The save is over, whether it was committed or put back.
    pub(crate) fn forget_save(&self) {
        let _ = atomic::remove_file(&self.note_path());
    }

    /// Whether a save was killed here, or is running now.
    pub(crate) fn has_noted_save(&self) -> bool {
        self.note_path().exists()
    }

    /// Finish the save of a writer that was killed. The caller has the write
    /// lock, so the writer is gone. What it wrote is committed as it would
    /// have been: its files, its message, its author. A file that was not
    /// written yet, or that somebody changed since, stays as it is.
    pub(crate) fn finish_killed_save(&self) {
        let Ok(text) = std::fs::read_to_string(self.note_path()) else {
            return;
        };
        // Somebody's git is at work, or a killed one left its lock: later.
        if wait_for_git(&self.repo).is_some() {
            return;
        }
        if let Some(save) = Unfinished::parse(&text) {
            match self.finish(&save) {
                Ok(true) => {}
                Ok(false) => return,
                Err(e) => tracing::warn!(
                    "a save was interrupted and cannot be finished; its files stay as they are, \
                     not committed: {e}"
                ),
            }
        }
        self.forget_save();
    }

    /// `false` when git's index could not follow yet.
    fn finish(&self, save: &Unfinished) -> Result<bool, DitError> {
        // Killed after its commit: only git's index is behind.
        self.repo.catch_up_index(save.base.as_deref())?;
        let mut paths = save.done(self.repo.root());
        let old = self.repo.older_than_head(Some(&paths))?;
        paths.retain(|path| old.iter().all(|file| file.path != *path));
        if paths.is_empty() {
            return Ok(true);
        }
        let base = self.repo.head().ok();
        let saved = self.commit_as(base.as_deref(), &save.author, &save.message, &paths)?;
        if let Some(commit) = &saved.commit {
            tracing::info!("finished a save that was interrupted, as commit {commit}");
        }
        Ok(saved.index_current)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn a_note_reads_back_as_it_was_written() {
        let files = [
            ("docs/with space.md".to_owned(), Some(&b"text"[..])),
            ("docs/gone.md".to_owned(), None),
        ];
        let save = Unfinished::new(None, "", "subject\n\nbody\n", files.into_iter());
        assert_eq!(Unfinished::parse(&save.to_text()), Some(save));
    }

    #[test]
    fn a_damaged_note_is_no_save() {
        assert_eq!(Unfinished::parse(""), None);
        assert_eq!(Unfinished::parse("abc\n-farid\nhalf"), None);
    }
}
