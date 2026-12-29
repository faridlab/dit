//! Committing a save: exactly the paths it wrote, on top of the commit the
//! branch is at.
//!
//! git's index is not a safe base for a commit DIT makes by itself. It holds
//! what a person staged, and it can be older than the branch: a commit in a
//! second worktree of the same branch, a push into this clone, or a git
//! killed at a bad moment moves the branch and leaves the index. Committing
//! the whole index then undoes that commit without a word.
//!
//! So a save has an index of its own, made from HEAD, and an ordinary
//! `git commit` runs on it: hooks, signing and author work, what a hook
//! stages is committed, and git's own index is not locked however long a hook
//! takes. (`git commit --only` also keeps to the paths, but throws away what a
//! hook staged as soon as it has committed it, and holds that lock.) Then
//! git's index catches up with what the commit changed.

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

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

/// The name of a save's own index in the git directory, before the process id.
const OWN_INDEX: &str = "dit-index-";

/// After this long the index of a killed save goes. No sooner: the git it
/// started may still run, and without the file it would commit an empty tree.
const OWN_INDEX_KEPT: Duration = Duration::from_secs(24 * 60 * 60);

/// How far back, and for how many files, the check of a whole workspace looks.
/// It only informs; a save looks at the whole history of its own files.
const CHECKED_COMMITS: &str = "1000";
const CHECKED_FILES: usize = 100;

/// What [`Repo::commit_paths`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    /// The new commit; `None` when nothing differed from HEAD.
    pub commit: Option<String>,
    /// Whether git's index has what the commit changed. It does not when
    /// another git held it; [`Repo::catch_up_index`] does it later.
    pub index_current: bool,
}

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
    /// of the commit. [`VcsError::BranchMoved`] when the branch is no longer at
    /// `base`. After any failure the branch and git's index are as they were.
    pub fn commit_paths(
        &self,
        base: Option<&str>,
        paths: &[String],
        message: &str,
        author: Option<&CommitAuthor>,
    ) -> Result<Saved, VcsError> {
        let own = OwnIndex::create(self)?;
        let from = base.unwrap_or(EMPTY_TREE);
        // Reading a tree takes several times as long as seeing that the index
        // has it already, as it does when nothing is staged.
        if self
            .on_index(&own, &["diff-index", "--cached", "--quiet", from])
            .is_err()
        {
            self.on_index(&own, &["read-tree", "--reset", from])?;
        }
        let (there, removed): (Vec<String>, Vec<String>) = paths
            .iter()
            .cloned()
            .partition(|path| self.root().join(path).symlink_metadata().is_ok());
        self.change(own.git(), &["add"], &there)?;
        self.change(own.git(), DROP, &removed)?;
        let out = commit_command(author)
            .env(INDEX, &own.0)
            .args(["commit", "-m", message])
            .current_dir(self.root())
            .output()
            .map_err(|_| VcsError::GitMissing)?;
        let commit = match self.committed(message, &out)? {
            true => Some(self.on_base(base, &own)?),
            false => None,
        };
        let index_current = self.index_follows(base, commit.as_deref(), paths).is_ok();
        Ok(Saved {
            commit,
            index_current,
        })
    }

    /// Make sure that the commit just made is on `base`, and return it. git
    /// refuses to commit when the branch moves while it runs, but it may have
    /// moved just before; the commit then undoes that change, and is taken
    /// back. HEAD may also be a commit somebody made on top since.
    fn on_base(&self, base: Option<&str>, own: &OwnIndex) -> Result<String, VcsError> {
        let (head, parent) = self.with_parent("HEAD")?;
        if parent.as_deref() == base {
            return Ok(head);
        }
        let tree = self.on_index(own, &["write-tree"])?;
        let made_from = |commit: &str| self.git(&["rev-parse", &format!("{commit}^{{tree}}")]);
        match parent {
            Some(moved) if made_from(&head)? == tree => {
                self.git(&["update-ref", "HEAD", &moved, &head])?;
                Err(VcsError::BranchMoved)
            }
            Some(ours)
                if made_from(&ours)? == tree && self.with_parent(&ours)?.1.as_deref() == base =>
            {
                Ok(ours)
            }
            _ => Ok(head),
        }
    }

    /// The commit a revision names, and its first parent.
    fn with_parent(&self, rev: &str) -> Result<(String, Option<String>), VcsError> {
        let line = self.git(&["rev-list", "--parents", "-n", "1", rev])?;
        let mut ids = line.split(' ').map(str::to_owned);
        Ok((ids.next().unwrap_or_default(), ids.next()))
    }

    /// Bring git's index up to `commit`, the one just made: the save's own
    /// `paths`, and what a hook added to it, except where the index had
    /// something else than the commit before — a person staged that.
    fn index_follows(
        &self,
        base: Option<&str>,
        commit: Option<&str>,
        paths: &[String],
    ) -> Result<(), VcsError> {
        let Some(commit) = commit else {
            // Nothing to commit. A removed file that was only ever staged is
            // still in the index.
            let gone = |path: &&String| self.root().join(path).symlink_metadata().is_err();
            return self.unstage(&paths.iter().filter(gone).cloned().collect::<Vec<_>>());
        };
        // In one step, unless one of the paths it changed was staged: git then
        // refuses the whole step.
        let step = ["read-tree", "-i", "-m", base.unwrap_or(EMPTY_TREE), commit];
        if self.git(&step).is_ok() {
            return Ok(());
        }
        let mut behind = paths.to_vec();
        let lagging = self.lagging(base, commit)?;
        behind.extend(
            lagging
                .into_iter()
                .map(|(path, _)| path)
                .filter(|path| !paths.contains(path)),
        );
        self.unstage(&behind)
    }

    /// Bring git's index up to HEAD for what changed since `from` and is the
    /// same here as in HEAD, where the index still has what `from` had: a save
    /// that was killed after its commit leaves it so. Nothing a person staged
    /// or edited fits that.
    pub fn catch_up_index(&self, from: Option<&str>) -> Result<(), VcsError> {
        let Ok(head) = self.head() else {
            return Ok(());
        };
        let mut behind = Vec::new();
        for (path, committed) in self.lagging(from, &head)? {
            if self.blob_on_disk(&path)? == committed {
                behind.push(path);
            }
        }
        self.unstage(&behind)
    }

    /// The paths that differ between two commits and that the index has as in
    /// the first, each with its blob in the second.
    fn lagging(
        &self,
        from: Option<&str>,
        to: &str,
    ) -> Result<Vec<(String, Option<String>)>, VcsError> {
        let from = from.unwrap_or(EMPTY_TREE);
        let staged: HashSet<String> = self
            .changes(&["diff-index", "--cached", from])?
            .into_iter()
            .map(|(path, _)| path)
            .collect();
        let mut changed = self.changes(&["diff-tree", "-r", from, to])?;
        changed.retain(|(path, _)| !staged.contains(path));
        Ok(changed)
    }

    /// The paths a plumbing diff lists, each with its blob on the second side.
    fn changes(&self, diff: &[&str]) -> Result<Vec<(String, Option<String>)>, VcsError> {
        let mut args = diff.to_vec();
        args.extend(["--raw", "--no-abbrev", "--no-renames", "-z"]);
        let mut fields = self.run_z(&args)?.into_iter();
        let mut found = Vec::new();
        // `:<mode> <mode> <blob> <blob> <status>`, then the path.
        while let (Some(change), Some(path)) = (fields.next(), fields.next()) {
            found.push((path, change.split(' ').nth(3).and_then(blob)));
        }
        Ok(found)
    }

    /// Take paths back out of git's index, to what HEAD has. On a repository
    /// with no commit yet there is no HEAD to reset to, so the paths are
    /// simply dropped from the index.
    pub fn unstage(&self, paths: &[String]) -> Result<(), VcsError> {
        let git = || Command::new("git");
        self.change(git(), &["reset", "-q"], paths)
            .or_else(|e| match self.head() {
                Ok(_) => Err(e),
                Err(_) => self.change(git(), DROP, paths),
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

    fn on_index(&self, own: &OwnIndex, args: &[&str]) -> Result<String, VcsError> {
        let out = self.output_of(own.git(), args)?;
        Ok(String::from_utf8_lossy(&out).trim().to_owned())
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
pub(crate) fn commit_command(author: Option<&CommitAuthor>) -> Command {
    let mut git = Command::new("git");
    if let Some(author) = author {
        git.env("GIT_AUTHOR_NAME", author.name())
            .env("GIT_AUTHOR_EMAIL", author.email());
    }
    git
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

/// The variable that tells git, and every hook it runs, which index to use.
const INDEX: &str = "GIT_INDEX_FILE";

/// Drop paths from an index, whether or not it has them.
const DROP: &[&str] = &["rm", "-q", "--cached", "--ignore-unmatch"];

/// An index only one save uses, beside git's own, where nothing tracks it.
/// Removed with git's lock on it when this is dropped.
struct OwnIndex(PathBuf);

impl OwnIndex {
    fn create(repo: &Repo) -> Result<OwnIndex, VcsError> {
        let git_dir = repo.git_dir()?;
        for entry in std::fs::read_dir(&git_dir)?.flatten() {
            let ours = entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with(OWN_INDEX));
            let made = entry.metadata().and_then(|m| m.modified());
            let age = made.ok().and_then(|made| made.elapsed().ok());
            if ours && age.is_some_and(|age| age > OWN_INDEX_KEPT) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        let own = OwnIndex(git_dir.join(format!("{OWN_INDEX}{}", std::process::id())));
        own.remove();
        // Starting from git's index, not from nothing: it knows the size and
        // time of every file, and without them git reads each file again.
        let shared = git_dir.join("index");
        if shared.exists() {
            std::fs::copy(shared, &own.0)?;
        }
        Ok(own)
    }

    fn git(&self) -> Command {
        let mut git = Command::new("git");
        git.env(INDEX, &self.0);
        git
    }

    fn remove(&self) {
        let _ = std::fs::remove_file(&self.0);
        let _ = std::fs::remove_file(Path::new(&self.0).with_extension("lock"));
    }
}

impl Drop for OwnIndex {
    fn drop(&mut self) {
        self.remove();
    }
}
