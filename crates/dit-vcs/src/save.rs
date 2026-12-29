//! Committing a save: exactly the paths it wrote, on top of the commit the
//! branch is at.
//!
//! git's index is not a safe base for a commit DIT makes by itself. It holds
//! what a person staged, and it can be older than the branch: a commit in a
//! second worktree of the same branch, a push into this clone, or a git
//! killed at a bad moment moves the branch and leaves the index. Committing
//! the whole index then undoes that commit without a word.
//!
//! So a save commits git's index only when it equals the commit the save is
//! built on, which is the usual case: hooks and people then see what an
//! ordinary `git commit` shows them. When it holds anything else, the save
//! commits an index of its own ([`OWN_INDEX`]), made from that commit.
//! (`git commit --only` also keeps to the paths, but throws away what a hook
//! staged as soon as it has committed it, and locks git's index while hooks
//! run.)

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use crate::git::{CommitAuthor, Repo, VcsError};
use crate::history::EMPTY_TREE;

/// Up to this many bytes of paths go on the command line; a longer list goes
/// through standard input, where no system limit applies. The command line is
/// preferred because only there git on macOS matches a decomposed name (`e`
/// and an accent) with the composed one in its index.
const COMMAND_LINE: usize = 16_000;

/// How many paths one `status` or `log` is asked about; neither reads a list
/// from standard input.
const PATHS_AT_ONCE: usize = 100;

/// A save's own index, in the git directory. After the commit it becomes a
/// link to git's index: a hook may have left a process behind that commits
/// later with the index it was given, and from an index that is gone or out of
/// date that commit would remove files. Without links it ends as a file git
/// refuses, and that late commit fails.
const OWN_INDEX: &str = "dit-index";

/// How far back, and for how many files, the check of a whole workspace looks.
/// It only informs; a save looks at the whole history of its own files.
const CHECKED_COMMITS: &str = "1000";
const CHECKED_FILES: usize = 100;

/// A file in the working tree that is older than HEAD.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OldFile {
    pub path: String,
    /// HEAD no longer has it.
    pub deleted: bool,
}

/// One path in the three places git keeps it, as blob ids; `None` where it is
/// absent.
struct Copies {
    path: String,
    head: Option<String>,
    index: Option<String>,
    disk: Option<String>,
}

impl Copies {
    /// The versions here that are not HEAD's: each may be somebody's edit or
    /// an old version.
    fn differing(&self) -> impl Iterator<Item = &String> {
        [&self.index, &self.disk]
            .into_iter()
            .filter(|copy| **copy != self.head)
            .flatten()
    }
}

impl Repo {
    /// Commit exactly `paths` as they are on disk — written, new or removed —
    /// on top of `base`, the commit the caller read them at; `None` before
    /// the first commit. Everything else that is staged stays staged and out
    /// of the commit. `Ok(None)` when nothing differed from `base`.
    /// [`VcsError::BranchMoved`] when the branch is no longer at `base`; after
    /// that, and any failure but [`VcsError::Overtaken`], there is no commit
    /// and nothing of the save is staged.
    pub fn commit_paths(
        &self,
        base: Option<&str>,
        paths: &[String],
        message: &str,
        author: Option<&CommitAuthor>,
    ) -> Result<Option<String>, VcsError> {
        let from = base.unwrap_or(EMPTY_TREE);
        let staged: HashSet<String> = self
            .run_z(&[
                "diff-index",
                "--cached",
                "--name-only",
                "--no-renames",
                "-z",
                "--end-of-options",
                from,
            ])?
            .into_iter()
            .collect();
        // Staged in git's index too when the save has its own: somebody who
        // commits while a hook of this save runs would undo it otherwise.
        let free: Vec<String> = paths
            .iter()
            .filter(|path| !staged.contains(*path))
            .cloned()
            .collect();
        let made = self.stage(None, &free).and_then(|()| {
            let own = match staged.is_empty() {
                true => None,
                false => Some(self.own_index(from, paths)?),
            };
            let made = self.commit_staged(base, own.as_deref(), message, author);
            if let Some(own) = &own {
                link_to_the_index(own);
            }
            made
        });
        // What git's index still has to take from HEAD. Should that fail, the
        // save itself is not affected.
        let behind = match &made {
            Err(_) => free,
            Ok(_) if staged.is_empty() => return made,
            Ok(_) => {
                let mut behind = paths.to_vec();
                // What a hook added, except where a person staged something.
                behind.extend(
                    self.run_z(&[
                        "diff-tree",
                        "-r",
                        "--name-only",
                        "--no-renames",
                        "-z",
                        from,
                        "HEAD",
                    ])
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|path| !staged.contains(path) && !paths.contains(path)),
                );
                behind
            }
        };
        let _ = self.unstage(&behind);
        made
    }

    /// An index with what `from` has and `paths` as they are on disk. It gets
    /// its name when it is complete, so nobody ever finds half of it there.
    fn own_index(&self, from: &str, paths: &[String]) -> Result<PathBuf, VcsError> {
        let git_dir = self.git_dir()?;
        let own = git_dir.join(OWN_INDEX);
        let new = own.with_extension("new");
        // A save that was killed can have left these.
        for file in [
            new.clone(),
            own.with_extension("new.lock"),
            own.with_extension("lock"),
        ] {
            let _ = std::fs::remove_file(file);
        }
        // Starting from git's index, not from nothing: it knows the size and
        // time of every file, and without them git reads each file again.
        let shared = git_dir.join("index");
        if shared.exists() {
            std::fs::copy(shared, &new)?;
        }
        self.output_of(git_with(Some(&new)), &["read-tree", "--reset", from])?;
        self.stage(Some(&new), paths)?;
        std::fs::rename(&new, &own)?;
        Ok(own)
    }

    /// Put `paths` in an index as they are on disk, or take them out of it.
    fn stage(&self, index: Option<&Path>, paths: &[String]) -> Result<(), VcsError> {
        let (there, removed): (Vec<String>, Vec<String>) = paths
            .iter()
            .cloned()
            .partition(|path| self.root().join(path).symlink_metadata().is_ok());
        self.change(git_with(index), &["add"], &there)?;
        self.change(git_with(index), DROP, &removed)
    }

    /// Commit an index, and make sure that the commit is on `base`. git
    /// refuses to commit when the branch moves while it runs, but it may have
    /// moved just before; the commit then undoes that change, and is taken
    /// back.
    fn commit_staged(
        &self,
        base: Option<&str>,
        index: Option<&Path>,
        message: &str,
        author: Option<&CommitAuthor>,
    ) -> Result<Option<String>, VcsError> {
        let out = commit_as(git_with(index), author)
            .args(["commit", "-m", message])
            .current_dir(self.root())
            .output()
            .map_err(|_| VcsError::GitMissing)?;
        if !self.committed(message, &out)? {
            return Ok(None);
        }
        let (head, parent) = self.with_parent("HEAD")?;
        if parent.as_deref() == base {
            return Ok(Some(head));
        }
        // Not HEAD when a hook or a person has committed on top since; git
        // says which one it made: `[<branch> <commit>] <subject>`.
        let said = String::from_utf8_lossy(&out.stdout);
        let named = said
            .split_once("] ")
            .and_then(|(start, _)| start.rsplit(' ').next())
            .filter(|id| id.len() >= 4 && id.bytes().all(|b| b.is_ascii_hexdigit()));
        let (ours, parent) = self.with_parent(named.unwrap_or("HEAD"))?;
        if parent.as_deref() == base {
            return Ok(Some(ours));
        }
        let taken_back =
            parent.is_some_and(|moved| self.git(&["update-ref", "HEAD", &moved, &ours]).is_ok());
        Err(match taken_back {
            true => VcsError::BranchMoved,
            false => VcsError::Overtaken(ours),
        })
    }

    /// The commit a revision names, and its first parent.
    fn with_parent(&self, rev: &str) -> Result<(String, Option<String>), VcsError> {
        let line = self.git(&["rev-list", "--parents", "-n", "1", rev])?;
        let mut ids = line.split(' ').map(str::to_owned);
        Ok((ids.next().unwrap_or_default(), ids.next()))
    }

    /// Take paths back out of git's index, to what HEAD has. On a repository
    /// with no commit yet there is no HEAD to reset to, so the paths are
    /// simply dropped from the index.
    pub fn unstage(&self, paths: &[String]) -> Result<(), VcsError> {
        self.change(git_with(None), &["reset", "-q"], paths)
            .or_else(|e| match self.head() {
                Ok(_) => Err(e),
                Err(_) => self.change(git_with(None), DROP, paths),
            })
    }

    /// Run a command that changes an index on exactly `paths`, if any.
    fn change(&self, git: Command, args: &[&str], paths: &[String]) -> Result<(), VcsError> {
        if paths.is_empty() {
            return Ok(());
        }
        let out = self.on_paths(git, args, paths)?;
        match out.status.success() {
            true => Ok(()),
            false => Err(VcsError::Git {
                args: args.join(" "),
                stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            }),
        }
    }

    /// The blob git would store for the file on disk; `None` without a file.
    fn blob_on_disk(&self, path: &str) -> Result<Option<String>, VcsError> {
        match self.root().join(path).is_file() {
            true => self.git(&["hash-object", "--", path]).map(Some),
            false => Ok(None),
        }
    }

    /// The files among `paths`, or in the whole workspace, that are older
    /// than HEAD: committing them, or an edit of them, would undo a commit.
    ///
    /// A file that differs from HEAD is either somebody's edit or old. It is
    /// old when the file, or the index entry it was edited from, is a version
    /// that an earlier commit holds, or when HEAD has the path and the index
    /// does not. A person who staged an old version on purpose looks the
    /// same. A tracked file removed by hand does not count.
    ///
    /// For the whole workspace this looks at a limited number of files and
    /// commits, and only at files that differ from HEAD in the index too: that
    /// is what a branch that moved leaves, while an edit by hand does not.
    pub fn older_than_head(&self, paths: Option<&[String]>) -> Result<Vec<OldFile>, VcsError> {
        let copies = match paths {
            Some(paths) => {
                let mut copies = Vec::new();
                for some in paths.chunks(PATHS_AT_ONCE) {
                    copies.extend(self.copies_unlike_head(some)?);
                }
                copies
            }
            None => self.copies_unlike_head(&[])?,
        };
        // Before the first commit nothing can be older than it.
        if copies.is_empty() || self.head().is_err() {
            return Ok(Vec::new());
        }
        let since = match paths {
            Some(_) => None,
            None => self
                .git(&[
                    "rev-list",
                    "--first-parent",
                    "-n",
                    "1",
                    "--skip",
                    CHECKED_COMMITS,
                    "HEAD",
                ])
                .ok()
                .filter(|commit| !commit.is_empty()),
        };
        let mut old = Vec::new();
        for some in copies.chunks(PATHS_AT_ONCE) {
            let committed = self.committed_versions(some, since.as_deref())?;
            old.extend(
                some.iter()
                    .filter(|c| {
                        (c.head.is_some() && c.index.is_none())
                            || c.differing()
                                .any(|blob| committed.contains(&(c.path.clone(), blob.clone())))
                    })
                    .map(|c| OldFile {
                        path: c.path.clone(),
                        deleted: c.head.is_none(),
                    }),
            );
        }
        Ok(old)
    }

    /// The files whose copy on disk is not HEAD's. For named paths that
    /// includes untracked ones; no paths means every tracked file.
    fn copies_unlike_head(&self, paths: &[String]) -> Result<Vec<Copies>, VcsError> {
        let untracked = match paths.is_empty() {
            true => "--untracked-files=no",
            false => "--untracked-files=all",
        };
        let mut args = vec![
            // Only looking: never take the lock a person's git may want.
            "--no-optional-locks",
            "status",
            "--porcelain=v2",
            "-z",
            "--no-renames",
            "--ignore-submodules=all",
            untracked,
            "--",
        ];
        let specs: Vec<String> = paths.iter().map(|p| literal(p)).collect();
        args.extend(specs.iter().map(String::as_str));
        let mut found = Vec::new();
        let mut listed = HashSet::new();
        for entry in self.run_z(&args)? {
            // `1 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <path>`, or `? <path>`.
            let fields: Vec<&str> = entry.splitn(9, ' ').collect();
            let (path, head, index) = match fields[..] {
                ["1", _, _, _, _, _, head, index, path] => {
                    listed.insert(path.to_owned());
                    (path, blob(head), blob(index))
                }
                _ => match entry.strip_prefix("? ") {
                    // HEAD has it and the index does not: listed as both.
                    Some(path) if !listed.contains(path) => (path, None, None),
                    _ => continue,
                },
            };
            // Read, not taken from git's word that it equals the index: git
            // goes by size and time, and after a kill those can fit an old
            // entry of a new file.
            if paths.is_empty() && (index == head || found.len() == CHECKED_FILES) {
                continue;
            }
            let disk = self.blob_on_disk(path)?;
            if disk != head {
                found.push(Copies {
                    path: path.to_owned(),
                    head,
                    index,
                    disk,
                });
            }
        }
        Ok(found)
    }

    /// Every version of these files that a commit up to HEAD holds, or one
    /// after `since`, as path and blob id.
    fn committed_versions(
        &self,
        files: &[Copies],
        since: Option<&str>,
    ) -> Result<HashSet<(String, String)>, VcsError> {
        let range = since.map_or("HEAD".to_owned(), |since| format!("{since}..HEAD"));
        let specs: Vec<String> = files.iter().map(|c| literal(&c.path)).collect();
        // Both sides of every merge: an old file may be from either.
        let mut args = vec![
            "log",
            "--full-history",
            "-m",
            "--raw",
            "--no-abbrev",
            "--no-renames",
            "--format=",
            "-z",
            &range,
            "--",
        ];
        args.extend(specs.iter().map(String::as_str));
        let mut fields = self.run_z(&args)?.into_iter();
        let mut versions = HashSet::new();
        while let Some(field) = fields.next() {
            // `:<mode> <mode> <blob> <blob> <status>`, then the path.
            let Some(change) = field.trim_start_matches('\n').strip_prefix(':') else {
                continue;
            };
            let Some(path) = fields.next() else { break };
            for id in change.split(' ').skip(2).take(2).filter_map(blob) {
                versions.insert((path.clone(), id));
            }
        }
        Ok(versions)
    }

    /// Run `args` on exactly `paths`, whatever characters they hold.
    fn on_paths(
        &self,
        mut git: Command,
        args: &[&str],
        paths: &[String],
    ) -> Result<Output, VcsError> {
        let specs: Vec<String> = paths.iter().map(|p| literal(p)).collect();
        git.args(args).current_dir(self.root());
        if specs.iter().map(String::len).sum::<usize>() <= COMMAND_LINE {
            return git
                .arg("--")
                .args(&specs)
                .output()
                .map_err(|_| VcsError::GitMissing);
        }
        let mut child = git
            .args(["--pathspec-from-file=-", "--pathspec-file-nul"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| VcsError::GitMissing)?;
        let mut stdin = child.stdin.take().ok_or(VcsError::GitMissing)?;
        // From its own thread: git may answer while it is still reading.
        let writer = std::thread::spawn(move || stdin.write_all(specs.join("\0").as_bytes()));
        let out = child.wait_with_output()?;
        // A list cut short would commit part of the save; git that failed by
        // itself says why.
        if out.status.success() && !writer.join().is_ok_and(|w| w.is_ok()) {
            return Err(VcsError::Io(std::io::Error::other(
                "git did not read the whole list of paths",
            )));
        }
        Ok(out)
    }
}

/// `git`, set up to commit as `author`; the committer stays this clone's.
pub(crate) fn commit_as(mut git: Command, author: Option<&CommitAuthor>) -> Command {
    if let Some(author) = author {
        git.env("GIT_AUTHOR_NAME", author.name())
            .env("GIT_AUTHOR_EMAIL", author.email());
    }
    git
}

/// `git` on an index other than its own, for itself and every hook it runs.
fn git_with(index: Option<&Path>) -> Command {
    let mut git = Command::new("git");
    if let Some(index) = index {
        git.env("GIT_INDEX_FILE", index);
    }
    git
}

/// Make `own` another name of git's index, in one step. git follows the link,
/// also for its lock. Where links are not to be had it is made unusable.
fn link_to_the_index(own: &Path) {
    #[cfg(unix)]
    {
        let new = own.with_extension("new");
        if std::os::unix::fs::symlink("index", &new).is_ok() && std::fs::rename(new, own).is_ok() {
            return;
        }
    }
    make_unusable(own);
}

/// Leave something at `own` that git refuses to read. A commit made with it
/// later fails; with the old index, or none, it would undo what came after.
/// The text of git's `HEAD` file will do: it is there and is no index.
fn make_unusable(own: &Path) {
    let new = own.with_extension("new");
    if std::fs::copy(own.with_file_name("HEAD"), &new).is_ok() {
        let _ = std::fs::rename(new, own);
    }
}

/// A pathspec that means this one path from the top of the tree, also when
/// its name has `*`, `[` or a leading `:`.
fn literal(path: &str) -> String {
    format!(":(top,literal){path}")
}

/// A blob id as git lists it; all zeros stand for "no file".
fn blob(id: &str) -> Option<String> {
    (!id.bytes().all(|b| b == b'0')).then(|| id.to_owned())
}

/// Drop paths from an index, whether or not it has them.
const DROP: &[&str] = &["rm", "-q", "--cached", "--ignore-unmatch"];

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// Where links are not to be had, a process a hook left behind must fail
    /// to commit with the index of a save that is over, not undo later ones.
    #[test]
    fn a_late_commit_with_an_unusable_index_fails_and_changes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = Repo::init(tmp.path()).unwrap();
        repo.git(&["config", "user.name", "A"]).unwrap();
        repo.git(&["config", "user.email", "a@example.com"])
            .unwrap();
        let save = |text: &str| {
            std::fs::write(tmp.path().join("a.md"), text).unwrap();
            let base = repo.head().ok();
            repo.commit_paths(base.as_deref(), &["a.md".into()], text, None)
                .unwrap();
        };
        save("one");
        let own = tmp.path().join(".git").join(OWN_INDEX);
        std::fs::copy(tmp.path().join(".git/index"), &own).unwrap();
        make_unusable(&own);
        save("two");
        let head = repo.head().unwrap();

        std::fs::write(tmp.path().join("log.txt"), "late").unwrap();
        for args in [
            &["add", "log.txt"][..],
            &["commit", "-qm", "late"],
            &["commit", "-qam", "late"],
        ] {
            let out = git_with(Some(&own))
                .args(args)
                .current_dir(tmp.path())
                .output()
                .unwrap();
            assert!(!out.status.success(), "git {args:?} went through");
        }
        assert_eq!(repo.head().unwrap(), head);
    }
}
