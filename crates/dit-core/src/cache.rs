//! DIT's own folder must be DIT's own. `.dit-cache` holds the index, the sync
//! stamp and the write lock; git normally ignores it, but anybody who can push
//! can commit one. Its files would then be opened as if DIT had written them,
//! and a link in its place would lead DIT's writes out of the workspace. So a
//! cache folder git tracks is refused, whole (DESIGN.md §17.4).
//!
//! What git tracks is read from git's index: it lists what a clone, a pull, a
//! stopped rebase or merge put into the working tree of this worktree.

use std::path::Path;

use dit_index::Index;
use dit_model::CACHE_DIR;
use dit_vcs::Repo;

use crate::{Dit, DitError, CODE_DIR};

/// Why the cache folder `dir` of `repo` is not used: git tracks it.
pub(crate) fn problem(repo: &Repo, dir: &str) -> Result<Option<String>, DitError> {
    Ok(repo.tracked_at(dir)?.map(|name| {
        format!(
            "git tracks `{name}` in this repository, so what is in it may not come from DIT, and \
             DIT does not open it. Run `git rm -rf {name}` at the top of the repository, commit, \
             and keep `{dir}/` in .gitignore; DIT then makes a fresh one. Nothing is lost: it \
             only holds what DIT can build again from git."
        )
    }))
}

/// Refuse to use the cache folder `dir` of `repo` when git tracks it. Asked
/// before anything in the folder is opened.
pub(crate) fn refuse_tracked(repo: &Repo, dir: &str) -> Result<(), DitError> {
    match problem(repo, dir)? {
        Some(why) => Err(DitError::Refuse(why)),
        None => Ok(()),
    }
}

/// [`refuse_tracked`] for a folder about to become a workspace. One that is
/// not a repository yet has never been opened by DIT, so a cache already in it
/// came with it, from an unpacked archive for example.
pub(crate) fn refuse_before_init(path: &Path) -> Result<(), DitError> {
    if path.join(".git").exists() {
        return refuse_tracked(&Repo::open(path)?, CACHE_DIR);
    }
    if path.join(CACHE_DIR).symlink_metadata().is_ok() {
        return Err(DitError::Refuse(format!(
            "{} already holds a `{CACHE_DIR}` that DIT did not make here, so DIT does not open \
             it — delete it, then run `dit init` again",
            path.display()
        )));
    }
    Ok(())
}

impl Dit {
    /// Why the workspace holding `path` cannot be opened, when git tracks its
    /// cache folder — for `dit doctor`, which reports it instead of failing
    /// on it.
    pub fn cache_problem(path: &Path) -> Result<Option<String>, DitError> {
        problem(&Repo::open(path)?, CACHE_DIR)
    }

    fn own_dir(&self) -> &'static str {
        if self.code_only {
            CODE_DIR
        } else {
            CACHE_DIR
        }
    }

    /// Refuse when git has come to track the cache folder since the workspace
    /// was opened.
    pub(crate) fn refuse_tracked_cache(&self) -> Result<(), DitError> {
        refuse_tracked(&self.repo, self.own_dir())
    }

    /// [`Dit::refuse_tracked_cache`], remembering the refusal; the first call
    /// after the folder is gone from git opens a fresh index. The connection
    /// held until then is to files git has replaced.
    pub(crate) fn guard_cache(&mut self) -> Result<(), DitError> {
        let allowed = self.refuse_tracked_cache();
        if allowed.is_err() {
            self.cache_refused = true;
        } else if self.cache_refused {
            let dir = self.repo.root().join(self.own_dir());
            self.index = Index::open(&dir.join("index.sqlite"))?;
            self.cache_refused = false;
        }
        allowed
    }

    /// For a process that keeps the workspace open: while the cache folder is
    /// refused, look whether it was repaired, and answer with the refusal
    /// until then. Costs nothing otherwise.
    pub fn recover_cache(&mut self) -> Result<(), DitError> {
        if self.cache_refused {
            self.guard_cache()?;
            self.catch_up()?;
        }
        Ok(())
    }
}
