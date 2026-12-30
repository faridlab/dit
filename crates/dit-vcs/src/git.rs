//! A thin, honest wrapper around the `git` binary.
//!
//! Git operations that change history — push, merge, rebase — genuinely do
//! not exist in the pure-Rust git libraries, so this workspace shells out to
//! the real git instead of pretending otherwise. Everything git-related
//! lives in this one crate: no other crate may spawn a git command, which
//! keeps the boundary between "reads the index" and "talks to git" visible
//! in every dependency graph.
//!
//! Conventions:
//! - every command captures its output; nothing is ever printed by a call
//!   here (printing is the CLI's job),
//! - failures carry the command and git's own stderr verbatim, because
//!   "merge failed" with no stderr has cost more debugging hours than any
//!   other error shape,
//! - paths passed to git are always repo-relative strings, never absolute
//!   paths, so the errors quote what git saw.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

/// One diagnostic line per error, with git's own words attached.
/// One matching line of [`Repo::grep_head`].
#[derive(Debug, Clone)]
pub struct GrepLine {
    pub path: String,
    pub line: u32,
    pub text: String,
}

#[derive(Debug, thiserror::Error)]
pub enum VcsError {
    #[error("`git {args}` failed:\n{stderr}")]
    Git { args: String, stderr: String },
    #[error("`{0}` is not inside a git repository")]
    NotARepository(String),
    #[error("git is not installed or not on PATH")]
    GitMissing,
    #[error(
        "the frontmatter merge driver is not configured — refusing to rebase, because a \
         rebase without it can silently discard someone's changes. Run `dit install-driver` \
         first."
    )]
    MergeDriverNotConfigured,
    #[error("cannot rebase: the working tree has uncommitted changes ({0})")]
    DirtyWorktree(String),
    /// An earlier sync stopped, its files are resolved, and nobody continued.
    #[error(
        "nothing was synced: an earlier sync stopped halfway here and is not finished. Its files \
         are marked as resolved, so run `git rebase --continue`, then sync again. To go back to \
         before that sync instead, run `git rebase --abort`."
    )]
    RebaseUnfinished,
    /// The caller's guard around the rebase could not be taken — another
    /// process holds the workspace. Carries the holder's name.
    #[error("another DIT process is writing to this workspace: {0}")]
    Busy(String),
    /// The branch moved between reading the files and committing them.
    #[error("another commit was made here at the same moment")]
    BranchMoved,
    /// The same, found too late: something is committed on top already.
    #[error(
        "your change is committed as {0}, but another commit was made here at the same moment and \
         this one undoes a part of it. DIT cannot take it back, because a later commit is on top: \
         look at `git show {0}` and put back what is missing"
    )]
    Overtaken(String),
    /// The branch to take in has DIT's own cache folder committed. Taking it
    /// would put files, or a link out of the workspace, where DIT keeps its
    /// index and its locks.
    #[error(
        "`{branch}` on `{remote}` has DIT's own folder `{name}` committed, so nothing was taken \
         from it. That folder is made anew on every machine and does not belong in git. In a \
         clone of the repository, run `git pull`, then `git rm -rf {name}`, commit and push; \
         after that this workspace syncs again."
    )]
    CacheOnRemote {
        remote: String,
        branch: String,
        name: String,
    },
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Where a clone records the held branches it made (ADR 0040).
const HELD_MARKS: &str = "refs/dit/held";

/// Where a clone keeps commits that would otherwise belong to nothing.
const SET_ASIDE: &str = "refs/dit/undone";

/// A git repository on disk.
#[derive(Debug, Clone)]
pub struct Repo {
    root: PathBuf,
}

/// Who a commit is by, when that is not this clone's own identity: a team
/// server commits what a signed-in person did (ADR 0037), so the author is
/// the person and the committer stays the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitAuthor {
    name: String,
    email: String,
}

impl CommitAuthor {
    /// An author from what a person typed about themselves. A control
    /// character, `<` or `>` could end the author line early and write a
    /// header of its own, so none is kept; a name or an email with nothing
    /// left that git accepts becomes `alias` and `<alias>@dit.local`.
    pub fn new(name: &str, email: &str, alias: &str) -> CommitAuthor {
        let name: String = name
            .chars()
            .filter(|c| !matches!(c, '<' | '>'))
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        let email: String = email
            .chars()
            .filter(|c| !c.is_control() && !c.is_whitespace() && !matches!(c, '<' | '>'))
            .collect();
        CommitAuthor {
            name: if git_drops_all_of(&name) {
                alias.to_owned()
            } else {
                name
            },
            email: if git_drops_all_of(&email) {
                format!("{alias}@dit.local")
            } else {
                email
            },
        }
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn email(&self) -> &str {
        &self.email
    }
}

/// Git trims these from both ends of a name; a name made only of them is
/// refused by some versions ("name consists only of disallowed characters").
fn git_drops_all_of(text: &str) -> bool {
    text.chars()
        .all(|c| c <= ' ' || matches!(c, '.' | ',' | ':' | ';' | '"' | '\\' | '\''))
}

/// The part of `tracked` that names `path` or something above it, or `None`
/// when they are different files.
fn spelled_like(tracked: &str, path: &str) -> Option<String> {
    let same: Vec<&str> = tracked
        .split('/')
        .zip(path.split('/'))
        .map(|(a, b)| a.eq_ignore_ascii_case(b).then_some(a))
        .collect::<Option<_>>()?;
    Some(same.join("/"))
}

/// What happened when a rebase ran.
#[derive(Debug, PartialEq)]
pub enum RebaseOutcome {
    /// The rebase completed; every commit was replayed.
    Clean,
    /// The rebase stopped on conflicts. The listed files contain markers and
    /// the repository is mid-rebase — that is a state to report, not an
    /// error to unwind.
    Conflicted(Vec<PathBuf>),
}

impl Repo {
    /// `git init` a fresh repository with a deterministic initial branch.
    pub fn init(path: &Path) -> Result<Repo, VcsError> {
        run_in(path, &["init", "--initial-branch=main"])?;
        Repo::open(path)
    }

    /// Open the repository containing `path` (resolves to the worktree root).
    pub fn open(path: &Path) -> Result<Repo, VcsError> {
        let out = Command::new("git")
            .args(["rev-parse", "--show-toplevel"])
            .current_dir(path)
            .output()
            .map_err(|_| VcsError::GitMissing)?;
        if !out.status.success() {
            return Err(VcsError::NotARepository(path.display().to_string()));
        }
        let root = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        Ok(Repo {
            root: PathBuf::from(root),
        })
    }

    /// Clone `url` into `to` (a fresh directory that must not exist yet).
    pub fn clone(url: &Path, to: &Path) -> Result<Repo, VcsError> {
        let url = url.display().to_string();
        let to_str = to.display().to_string();
        let parent = to.parent().unwrap_or(Path::new(".")).to_path_buf();
        run_in(&parent, &["clone", &url, &to_str])?;
        Repo::open(to)
    }

    /// Clone a working repository into a bare one — how test and fixture
    /// remotes are built. Production remotes are real URLs, not local paths.
    pub fn clone_to_bare(from: &Path, to: &Path) -> Result<(), VcsError> {
        let from = from.display().to_string();
        let to_str = to.display().to_string();
        let parent = to.parent().unwrap_or(Path::new(".")).to_path_buf();
        run_in(&parent, &["clone", "--bare", &from, &to_str])
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Run an arbitrary git command in this repository, for the operations
    /// that do not need their own wrapper yet. Captured output, stderr in
    /// the error — same contract as every wrapper here.
    pub fn git(&self, args: &[&str]) -> Result<String, VcsError> {
        self.run(args)
    }

    /// Run git, capturing output. Non-zero exit becomes `VcsError::Git`
    /// carrying stderr verbatim.
    fn run(&self, args: &[&str]) -> Result<String, VcsError> {
        let out = self.run_bytes(args)?;
        Ok(String::from_utf8_lossy(&out).trim().to_owned())
    }

    /// The fields of a `-z` listing. Line-based output quotes a path with
    /// non-ASCII or control characters, and the quoted form names no file, so
    /// every command that answers with paths is asked for NUL separators and
    /// read through here, untrimmed.
    pub(crate) fn run_z(&self, args: &[&str]) -> Result<Vec<String>, VcsError> {
        let out = self.run_bytes(args)?;
        Ok(String::from_utf8_lossy(&out)
            .split('\0')
            .filter(|f| !f.is_empty())
            .map(str::to_owned)
            .collect())
    }

    fn run_bytes(&self, args: &[&str]) -> Result<Vec<u8>, VcsError> {
        self.output_of(Command::new("git"), args)
    }

    /// Run a git command that talks to a remote. git translates its messages
    /// and exits 128 for every failure, so [`VcsError::remote_failure`] reads
    /// the words: they have to be English on every machine.
    fn run_remote(&self, args: &[&str]) -> Result<String, VcsError> {
        let mut git = Command::new("git");
        git.env("LC_ALL", "C");
        let out = self.output_of(git, args)?;
        Ok(String::from_utf8_lossy(&out).trim().to_owned())
    }

    pub(crate) fn output_of(&self, mut git: Command, args: &[&str]) -> Result<Vec<u8>, VcsError> {
        let out = git
            .args(args)
            .current_dir(&self.root)
            .output()
            .map_err(|_| VcsError::GitMissing)?;
        if out.status.success() {
            Ok(out.stdout)
        } else {
            Err(VcsError::Git {
                args: args.join(" "),
                stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            })
        }
    }

    // -- identity -----------------------------------------------------------

    /// Set repo-local identity. Local, not global: a tool that quietly
    /// rewrites someone's global git config is unacceptable.
    pub fn set_identity(&self, name: &str, email: &str) -> Result<(), VcsError> {
        self.run(&["config", "user.name", name])?;
        self.run(&["config", "user.email", email])?;
        Ok(())
    }

    pub fn has_identity(&self) -> bool {
        self.run(&["config", "user.email"]).is_ok()
    }

    /// The DIT alias this clone attributes writes to (`dit.me` in the
    /// repo-local config). Repo-local like the identity above: the alias is
    /// a fact about this person at this clone, so it lives next to
    /// `user.email` rather than in a committed file everyone shares. `None`
    /// when unset.
    pub fn alias(&self) -> Option<String> {
        self.run(&["config", "--get", "dit.me"])
            .ok()
            .filter(|s| !s.is_empty())
    }

    /// Set the clone's DIT alias. Overwrites; never touches global config.
    pub fn set_alias(&self, alias: &str) -> Result<(), VcsError> {
        self.run(&["config", "dit.me", alias])?;
        Ok(())
    }

    // -- day-to-day plumbing -------------------------------------------------

    pub fn current_branch(&self) -> Result<String, VcsError> {
        self.run(&["rev-parse", "--abbrev-ref", "HEAD"])
    }

    /// Stage specific paths (`.` for everything).
    pub fn add(&self, pathspec: &str) -> Result<(), VcsError> {
        self.run(&["add", pathspec])?;
        Ok(())
    }

    /// Whether `ancestor` is in `descendant`'s history (a commit is its own
    /// ancestor). False when a rebase or amend rewrote it away, and for a
    /// commit this repository does not have.
    pub fn is_ancestor(&self, ancestor: &str, descendant: &str) -> bool {
        Command::new("git")
            .args(["merge-base", "--is-ancestor", ancestor, descendant])
            .current_dir(&self.root)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    /// Move or rename a tracked path. Repo-relative, forward-slash — the same
    /// convention as [`Repo::add`]. The layout migration uses this rather than
    /// write-plus-delete precisely because `git mv` keeps the change a rename:
    /// rename detection (`-M`) is what lets field history follow a moved file.
    pub fn mv(&self, from: &str, to: &str) -> Result<(), VcsError> {
        // git refuses when the destination's parent is missing; the caller
        // names where data should land, not the directories around it.
        if let Some(parent) = Path::new(to).parent() {
            let dir = self.root.join(parent);
            std::fs::create_dir_all(&dir).map_err(|e| VcsError::Git {
                args: format!("mv {from} {to}"),
                stderr: format!("cannot create {}: {e}", dir.display()),
            })?;
        }
        self.run(&["mv", from, to])?;
        Ok(())
    }

    /// Commit everything that is staged. Only for a tree known to be clean
    /// before the caller changed it; a save uses [`Repo::commit_paths`].
    /// `Ok(None)` when there was nothing to commit — callers treat that as
    /// success, not failure.
    pub fn commit(&self, message: &str) -> Result<Option<String>, VcsError> {
        self.commit_by(message, None)
    }

    /// [`Repo::commit`] with `author` as the commit's author. The committer
    /// is this clone's identity either way; `None` is the author's too.
    pub fn commit_by(
        &self,
        message: &str,
        author: Option<&CommitAuthor>,
    ) -> Result<Option<String>, VcsError> {
        let out = crate::save::commit_as(Command::new("git"), author)
            .args(["commit", "-m", message])
            .current_dir(&self.root)
            .output()
            .map_err(|_| VcsError::GitMissing)?;
        match self.committed(message, &out)? {
            true => self.head().map(Some),
            false => Ok(None),
        }
    }

    /// Whether a `git commit` that ended with `out` made a commit; `false`
    /// when it had nothing to commit.
    pub(crate) fn committed(
        &self,
        message: &str,
        out: &std::process::Output,
    ) -> Result<bool, VcsError> {
        if out.status.success() {
            return Ok(true);
        }
        // Depending on git version and state, "nothing to commit" lands on
        // either stream — and it is not an error. A dirty tree with nothing
        // staged gets its own phrases, meaning the same thing.
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let nothing_staged = [
            "nothing to commit",
            "no changes added to commit",
            "nothing added to commit",
        ]
        .iter()
        .any(|phrase| stderr.contains(phrase) || stdout.contains(phrase));
        if nothing_staged {
            return Ok(false);
        }
        Err(VcsError::Git {
            args: format!("commit -m {message:?}"),
            stderr: stderr.trim().to_owned(),
        })
    }

    pub fn head(&self) -> Result<String, VcsError> {
        self.run(&["rev-parse", "HEAD"])
    }

    /// Where git runs hooks from: `.git/hooks`, a worktree's, or whatever
    /// `core.hooksPath` points at. Absolute.
    pub fn hooks_dir(&self) -> Result<PathBuf, VcsError> {
        let out = self.run(&["rev-parse", "--git-path", "hooks"])?;
        let p = PathBuf::from(out.trim());
        Ok(if p.is_absolute() {
            p
        } else {
            self.root().join(p)
        })
    }

    /// Whether `path` is tracked in this repository.
    pub fn is_tracked(&self, path: &str) -> bool {
        self.run(&["ls-files", "--error-unmatch", "--", path])
            .is_ok()
    }

    /// What git tracks at `path`, the way git spells it: the file, link or
    /// folder there, or a file or link in place of a folder above it. `None`
    /// when nothing at or below `path` is tracked. Upper and lower case count
    /// as the same, as they are on the disks of most Macs and Windows machines.
    pub fn tracked_at(&self, path: &str) -> Result<Option<String>, VcsError> {
        let top = path.split('/').next().unwrap_or(path);
        let tracked = self.run_z(&["ls-files", "-z", "--", &format!(":(icase){top}")])?;
        Ok(tracked.iter().find_map(|name| spelled_like(name, path)))
    }

    /// [`Repo::tracked_at`] for a name at the top of the tree of `rev`.
    pub fn top_name_in(&self, rev: &str, name: &str) -> Result<Option<String>, VcsError> {
        let names = self.run_z(&["ls-tree", "-z", "--name-only", rev])?;
        Ok(names.into_iter().find(|n| n.eq_ignore_ascii_case(name)))
    }

    /// Whether git would leave `path` out of a commit — matched by an ignore
    /// rule, whether or not the file exists. `git check-ignore` answers in
    /// its exit code: 0 ignored, 1 not, anything else a real failure.
    pub fn is_ignored(&self, path: &str) -> Result<bool, VcsError> {
        let args = ["check-ignore", "-q", "--", path];
        let out = Command::new("git")
            .args(args)
            .current_dir(&self.root)
            .output()
            .map_err(|_| VcsError::GitMissing)?;
        match out.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(VcsError::Git {
                args: args.join(" "),
                stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            }),
        }
    }

    /// The commit a revision names.
    pub fn resolve(&self, rev: &str) -> Result<String, VcsError> {
        self.run(&[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{rev}^{{commit}}"),
        ])
    }

    /// True when no tracked file differs from HEAD and nothing is staged.
    pub fn is_clean(&self) -> Result<bool, VcsError> {
        let status = self.run(&["status", "--porcelain"])?;
        Ok(status.is_empty())
    }

    pub fn rev_list_count(&self, range: &str) -> Result<usize, VcsError> {
        let out = self.run(&["rev-list", "--count", range])?;
        out.parse::<usize>().map_err(|_| VcsError::Git {
            args: format!("rev-list --count {range}"),
            stderr: format!("unexpected output: {out:?}"),
        })
    }

    /// Whether a revision exists in this repository. A scenario pinned to a
    /// commit the spec's repo has never seen is a different problem from a
    /// stale one, and the two must not be reported as the same thing.
    pub fn has_commit(&self, rev: &str) -> bool {
        self.run(&["cat-file", "-e", &format!("{rev}^{{commit}}")])
            .is_ok()
    }

    /// How many commits have touched `path` since `since`, exclusive. This
    /// is the staleness question Morse asks of a spec (§20.4) and the same
    /// one `dit docs check` asks of a source: has the thing I was written
    /// against moved, and by how much?
    pub fn commits_touching_since(&self, since: &str, path: &str) -> Result<usize, VcsError> {
        self.commits_touching_between(since, "HEAD", path)
    }

    /// Commits touching `path` after `since`, up to `until`.
    pub fn commits_touching_between(
        &self,
        since: &str,
        until: &str,
        path: &str,
    ) -> Result<usize, VcsError> {
        let range = format!("{since}..{until}");
        let out = self.run(&[
            "rev-list",
            "--count",
            "--end-of-options",
            &range,
            "--",
            path,
        ])?;
        out.parse::<usize>().map_err(|_| VcsError::Git {
            args: format!("rev-list --count {range} -- {path}"),
            stderr: format!("unexpected output: {out:?}"),
        })
    }

    /// Commit time of a revision, in seconds since the epoch — used to work
    /// out which side of a merge git considers newer.
    pub fn commit_timestamp(&self, rev: &str) -> Option<i64> {
        self.run(&["log", "-1", "--format=%ct", rev])
            .ok()?
            .parse()
            .ok()
    }

    /// Git's blob id for `bytes`, without writing the object — a content
    /// hash that needs no hashing crate and matches what `git add` will
    /// record. Fed through stdin so binary content (NULs, non-UTF-8) is
    /// hashed byte for byte.
    pub fn blob_id(&self, bytes: &[u8]) -> Result<String, VcsError> {
        use std::io::Write;
        use std::process::Stdio;
        let mut child = Command::new("git")
            .args(["hash-object", "--stdin"])
            .current_dir(&self.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| VcsError::GitMissing)?;
        let mut stdin = child.stdin.take().ok_or(VcsError::GitMissing)?;
        // Written from its own thread so a large picture cannot fill the
        // pipe while git waits for us to read its answer.
        let input = bytes.to_vec();
        let writer = std::thread::spawn(move || stdin.write_all(&input));
        let out = child.wait_with_output().map_err(|_| VcsError::GitMissing)?;
        let wrote = writer.join().map_err(|_| VcsError::Git {
            args: "hash-object --stdin".to_owned(),
            stderr: "the writer thread panicked".to_owned(),
        })?;
        if !out.status.success() || wrote.is_err() {
            return Err(VcsError::Git {
                args: "hash-object --stdin".to_owned(),
                stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            });
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    }

    /// The bytes of a file at a revision (`HEAD:fixtures/a.png`), exactly —
    /// `None` when the path is not a file there. What a Morse file part sends
    /// (ADR 0027): the committed blob, never the working tree.
    pub fn blob_bytes(&self, revspec: &str) -> Option<Vec<u8>> {
        let kind = self.run(&["cat-file", "-t", revspec]).ok()?;
        if kind != "blob" {
            return None;
        }
        let out = Command::new("git")
            .args(["cat-file", "blob", revspec])
            .current_dir(&self.root)
            .output()
            .ok()?;
        out.status.success().then_some(out.stdout)
    }

    /// The text of a blob addressed the way `git show` addresses them, e.g.
    /// `:1:.dit/schema/workflow.yaml` for stage 1 (the common ancestor) of a
    /// file during a merge.
    pub fn show_text(&self, revspec: &str) -> Option<String> {
        self.run(&["show", "--end-of-options", revspec]).ok()
    }

    /// [`Repo::show_text`] with the blob's id, in one process.
    pub fn show_blob(&self, revspec: &str) -> Option<(String, String)> {
        let out = self
            .run_fed(&["cat-file", "--batch"], format!("{revspec}\n"))
            .ok()?;
        let end = out.iter().position(|byte| *byte == b'\n')?;
        // `<blob> blob <size>`, or `<revspec> missing`; then the content.
        let header = String::from_utf8_lossy(out.get(..end)?).into_owned();
        let (id, _) = header.split_once(" blob ")?;
        let text = String::from_utf8_lossy(out.get(end..)?).trim().to_owned();
        Some((text, id.to_owned()))
    }

    /// Every line of the committed text under `paths` matching an extended
    /// regular expression, binary files left out. No match is an empty list.
    pub fn grep_head(&self, pattern: &str, paths: &[String]) -> Result<Vec<GrepLine>, VcsError> {
        let mut args = vec!["grep", "-n", "-I", "-z", "-E", "-e", pattern, "HEAD", "--"];
        args.extend(paths.iter().map(String::as_str));
        let out = match self.run(&args) {
            Ok(out) => out,
            // `git grep` exits 1, saying nothing, when nothing matches.
            Err(VcsError::Git { stderr, .. }) if stderr.is_empty() => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        Ok(out
            .lines()
            .filter_map(|line| {
                let mut fields = line.splitn(3, '\0');
                let path = fields.next()?.strip_prefix("HEAD:")?.to_owned();
                let line = fields.next()?.parse().ok()?;
                let text = fields.next()?.to_owned();
                Some(GrepLine { path, line, text })
            })
            .collect())
    }

    /// The git blob sha of some bytes — the content hash this system already
    /// speaks — without writing anything into the repository. A digest page
    /// records this for the source it digests, and `dit doctor` recomputes
    /// it to say when the source moved.
    pub fn hash_bytes(&self, bytes: &[u8]) -> Result<String, VcsError> {
        use std::io::Write;
        use std::process::Stdio;
        let mut child = std::process::Command::new("git")
            .args(["hash-object", "--stdin"])
            .current_dir(&self.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| VcsError::GitMissing)?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| VcsError::Io(std::io::Error::other("the piped stdin vanished")))?;
        stdin.write_all(bytes).map_err(VcsError::Io)?;
        // Closed here: git hashes nothing until its input ends.
        drop(stdin);
        let out = child.wait_with_output().map_err(VcsError::Io)?;
        if !out.status.success() {
            return Err(VcsError::Io(std::io::Error::other("hash-object failed")));
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    }

    /// Read many blobs in one `git cat-file --batch` — the code map reads
    /// thousands of files at reindex, and a process per file was minutes.
    /// Results come back in the order asked; `None` for a sha the repository
    /// does not hold, and for content that is not UTF-8.
    pub fn read_blobs(&self, shas: &[String]) -> Result<Vec<Option<String>>, VcsError> {
        Ok(self
            .cat_file_batch(shas)?
            .into_iter()
            .map(|blob| blob.and_then(|bytes| String::from_utf8(bytes).ok()))
            .collect())
    }

    /// [`Repo::show_text`] for many blobs in one process: the same text for
    /// each sha (outer whitespace trimmed, bytes that are not UTF-8
    /// replaced), in the order asked, `None` for a sha the repository does
    /// not hold. What the index rebuild reads.
    pub fn show_texts(&self, shas: &[String]) -> Result<Vec<Option<String>>, VcsError> {
        Ok(self
            .cat_file_batch(shas)?
            .into_iter()
            .map(|blob| blob.map(|bytes| String::from_utf8_lossy(&bytes).trim().to_owned()))
            .collect())
    }

    /// The bytes of each object asked for, in order; `None` for one git
    /// calls missing. An answer cut short is an error, never a shorter list
    /// of files.
    fn cat_file_batch(&self, shas: &[String]) -> Result<Vec<Option<Vec<u8>>>, VcsError> {
        if shas.is_empty() {
            return Ok(Vec::new());
        }
        let args = ["cat-file", "--batch"];
        let input = shas.iter().map(|s| format!("{s}\n")).collect();
        let out = self.run_fed(&args, input)?;
        let cut_short = || VcsError::Git {
            args: args.join(" "),
            stderr: "the answer ended early".to_owned(),
        };

        let mut results = Vec::with_capacity(shas.len());
        let mut at = 0usize;
        for _ in shas {
            let nl = out[at..]
                .iter()
                .position(|&b| b == b'\n')
                .ok_or_else(cut_short)?;
            let header = String::from_utf8_lossy(&out[at..at + nl]).into_owned();
            at += nl + 1;
            // `<sha> <kind> <size>`, or `<sha> missing`.
            let Some(size) = header
                .split(' ')
                .nth(2)
                .and_then(|n| n.parse::<usize>().ok())
            else {
                results.push(None);
                continue;
            };
            let body = out.get(at..at + size).ok_or_else(cut_short)?;
            results.push(Some(body.to_vec()));
            // The content is followed by one newline.
            at += size + 1;
        }
        Ok(results)
    }

    /// Run git with `input` on its standard input and return its output,
    /// byte for byte — for the batch commands.
    pub(crate) fn run_fed(&self, args: &[&str], input: String) -> Result<Vec<u8>, VcsError> {
        use std::io::Write;
        use std::process::Stdio;
        let mut child = Command::new("git")
            .args(args)
            .current_dir(&self.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| VcsError::GitMissing)?;
        let mut stdin = child.stdin.take().ok_or(VcsError::GitMissing)?;
        // Written from its own thread: git answers while we are still asking,
        // and a full output pipe with nobody reading would deadlock both.
        let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
        let out = child.wait_with_output()?;
        let wrote = writer.join().is_ok_and(|w| w.is_ok());
        if !out.status.success() || !wrote {
            return Err(VcsError::Git {
                args: args.join(" "),
                stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            });
        }
        Ok(out.stdout)
    }

    /// Whether a local branch exists — a note pinned to a branch is fresh
    /// while it does, and merged or deleted is stale. The `refs/heads/`
    /// prefix keeps a branch name from being read as an option.
    pub fn has_branch(&self, name: &str) -> bool {
        self.run(&[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{name}"),
        ])
        .is_ok()
    }

    /// The commits in `since..head`, newest first — what one sync brought in,
    /// or what landed while a session waited (ADR 0036).
    pub fn commits_between(&self, since: &str, head: &str) -> Result<Vec<String>, VcsError> {
        let out = self.run(&["rev-list", &format!("{since}..{head}")])?;
        Ok(out.lines().map(str::to_owned).collect())
    }

    /// Paths added between two commits.
    pub fn added_paths(&self, from: &str, to: &str) -> Result<Vec<String>, VcsError> {
        self.run_z(&["diff", "--name-only", "--diff-filter=A", "-z", from, to])
    }

    /// Paths added between two commits with the author of the commit that
    /// added each — arrival kinds that name people, not only files. A commit
    /// made on somebody's behalf (its committer is not its author, as on a
    /// team server) is by the alias in its `Dit-Author` trailer, the name
    /// every other arrival uses; any other commit is by git's author.
    pub fn added_by_authors(
        &self,
        from: &str,
        to: &str,
    ) -> Result<Vec<(String, String)>, VcsError> {
        // Each commit answers `\x01` and who made it, then a newline before
        // its first path; the mark tells people from a path.
        let fields = self.run_z(&[
            "log",
            "--format=%x01%an%x02%ae%x02%cn%x02%ce%x02%(trailers:key=Dit-Author,valueonly,separator=%x02)",
            "--name-only",
            "--diff-filter=A",
            "-z",
            &format!("{from}..{to}"),
        ])?;
        let mut out_pairs = Vec::new();
        let mut author = None;
        for field in fields {
            if let Some(people) = field.strip_prefix('\u{1}') {
                let mut people = people.split('\u{2}');
                let mut next = || people.next().unwrap_or_default();
                let (name, email, committer, committer_email, alias) =
                    (next(), next(), next(), next(), next());
                let on_behalf = (name, email) != (committer, committer_email);
                author = Some(if on_behalf && !alias.is_empty() {
                    alias.to_owned()
                } else {
                    name.to_owned()
                });
                continue;
            }
            let path = field.strip_prefix('\n').unwrap_or(&field);
            if let Some(name) = &author {
                if !path.is_empty() {
                    out_pairs.push((name.clone(), path.to_owned()));
                }
            }
        }
        Ok(out_pairs)
    }

    /// Paths changed between two commits — added, modified or renamed — for
    /// arrival kinds that ask what moved, not only what is new.
    pub fn changed_paths(&self, from: &str, to: &str) -> Result<Vec<String>, VcsError> {
        self.run_z(&["diff", "--name-only", "-z", from, to])
    }

    /// `(status letter, path)` per file that differs between two revisions,
    /// renames followed; a renamed or copied file is listed under its new
    /// name.
    pub fn name_status(
        &self,
        from: &str,
        to: &str,
        pathspecs: &[&str],
    ) -> Result<Vec<(char, String)>, VcsError> {
        let mut args = vec!["diff", "--name-status", "-M", "-z", from, to, "--"];
        args.extend(pathspecs);
        let mut fields = self.run_z(&args)?.into_iter();
        let mut changes = Vec::new();
        // `<status>`, `<path>`; a rename or copy has its old path first.
        while let Some(status) = fields.next() {
            let Some(status) = status.chars().next() else {
                continue;
            };
            if matches!(status, 'R' | 'C') {
                fields.next();
            }
            if let Some(path) = fields.next() {
                changes.push((status, path));
            }
        }
        Ok(changes)
    }

    /// Walk `git log` with a custom format — the commit-trailer indexing
    /// pipeline builds on this.
    pub fn log_lines(&self, range: &str, format: &str) -> Result<Vec<String>, VcsError> {
        let out = self.run(&["log", &format!("--format={format}"), range])?;
        Ok(out.lines().map(str::to_owned).collect())
    }

    /// One `(path, blob_sha)` per file under a prefix, at HEAD — the state
    /// side of the index walks this to know what changed.
    pub fn ls_tree(&self, prefix: &str) -> Result<Vec<(String, String)>, VcsError> {
        self.ls_tree_at("HEAD", prefix)
    }

    /// `ls_tree` at any revision — a pinned branch read without checking it
    /// out.
    pub fn ls_tree_at(&self, rev: &str, prefix: &str) -> Result<Vec<(String, String)>, VcsError> {
        let out = self.run_z(&["ls-tree", "-r", "-z", rev, "--", prefix])?;
        let mut files = Vec::new();
        for line in &out {
            // <mode> <type> <sha>\t<path>
            let Some((meta, path)) = line.split_once('\t') else {
                continue;
            };
            let sha = meta.rsplit(' ').next().unwrap_or_default();
            if !sha.is_empty() {
                files.push((path.to_owned(), sha.to_owned()));
            }
        }
        Ok(files)
    }

    /// The text of each file at a revision, in the order asked; `None` for a
    /// path with no file there. Unlike [`Repo::show_text`], an unknown
    /// revision or an object git cannot read is an error, not an absent file.
    /// Two git processes however many files are asked for.
    pub fn texts_at(&self, rev: &str, paths: &[String]) -> Result<Vec<Option<String>>, VcsError> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let mut args = vec!["ls-tree", "-r", "-z", rev, "--"];
        args.extend(paths.iter().map(String::as_str));
        let listing = self.run_z(&args)?;
        // <mode> <type> <sha>\t<path>
        let files: Vec<(&str, String)> = listing
            .iter()
            .filter_map(|line| {
                let (meta, path) = line.split_once('\t')?;
                let (_, sha) = meta.split_once(" blob ")?;
                Some((path, sha.to_owned()))
            })
            .collect();
        let shas: Vec<String> = files.iter().map(|(_, sha)| sha.clone()).collect();
        let mut found = std::collections::HashMap::new();
        for ((path, sha), text) in files.into_iter().zip(self.show_texts(&shas)?) {
            let text = text.ok_or_else(|| VcsError::Git {
                args: format!("cat-file {sha}"),
                stderr: format!("the object of `{path}` cannot be read"),
            })?;
            found.insert(path, text);
        }
        Ok(paths
            .iter()
            .map(|path| found.get(path.as_str()).cloned())
            .collect())
    }

    // -- remotes --------------------------------------------------------------

    pub fn has_remote(&self, name: &str) -> bool {
        self.run(&["remote", "get-url", name]).is_ok()
    }

    pub fn add_remote(&self, name: &str, url: &Path) -> Result<(), VcsError> {
        let url = url.display().to_string();
        self.run(&["remote", "add", name, &url])?;
        Ok(())
    }

    pub fn fetch(&self, remote: &str, branch: &str) -> Result<(), VcsError> {
        self.run_remote(&["fetch", remote, branch]).map(drop)
    }

    /// How many commits `remote/branch` has that HEAD does not.
    pub fn behind_count(&self, remote: &str, branch: &str) -> Result<usize, VcsError> {
        self.rev_list_count(&format!("HEAD..{remote}/{branch}"))
    }

    /// Push, refusing to overwrite remote history.
    pub fn push(&self, remote: &str, branch: &str) -> Result<(), VcsError> {
        self.run_remote(&["push", remote, branch]).map(drop)
    }

    // -- held branches (ADR 0040) ----------------------------------------------

    /// The oldest commit HEAD has that `remote/branch` does not.
    pub fn oldest_unpushed(&self, remote: &str, branch: &str) -> Result<Option<String>, VcsError> {
        let range = format!("{remote}/{branch}..HEAD");
        let out = self.run(&["rev-list", "--topo-order", "--reverse", &range])?;
        Ok(out.lines().next().map(str::to_owned))
    }

    /// The commits of `tip` whose change `upstream` does not have, leaving out
    /// what `limit` has: neither the commit itself is there nor one with the
    /// same patch. A merge always counts, because what its author decided in
    /// it has no patch to compare.
    pub fn changes_missing_from(
        &self,
        upstream: &str,
        tip: &str,
        limit: &str,
    ) -> Result<Vec<String>, VcsError> {
        let picked = self.run(&["cherry", upstream, tip, limit])?;
        let merges = self.run(&[
            "rev-list",
            "--merges",
            tip,
            &format!("^{upstream}"),
            &format!("^{limit}"),
        ])?;
        Ok(picked
            .lines()
            .filter_map(|line| line.strip_prefix("+ "))
            .chain(merges.lines())
            .map(str::to_owned)
            .collect())
    }

    /// Push one commit to another branch of the remote. Never forced: a
    /// branch that has something else on it refuses.
    pub fn push_commit_to(&self, remote: &str, commit: &str, branch: &str) -> Result<(), VcsError> {
        self.run_remote(&["push", remote, &format!("{commit}:refs/heads/{branch}")])
            .map(drop)
    }

    /// The commit a branch of the remote is at now; `None` when the remote
    /// has no such branch.
    pub fn remote_tip(&self, remote: &str, branch: &str) -> Result<Option<String>, VcsError> {
        let name = format!("refs/heads/{branch}");
        let out = self.run_remote(&["ls-remote", remote, &name])?;
        // The name is a pattern to git: `refs/heads/x/refs/heads/<branch>`
        // matches it too.
        Ok(out
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .find(|(_, found)| *found == name)
            .map(|(tip, _)| tip.to_owned()))
    }

    /// Delete a branch on the remote, only while it is still at `tip`: the
    /// remote refuses when somebody pushed to it since `tip` was read.
    pub fn delete_remote_branch_at(
        &self,
        remote: &str,
        branch: &str,
        tip: &str,
    ) -> Result<(), VcsError> {
        self.run_remote(&[
            "push",
            &format!("--force-with-lease=refs/heads/{branch}:{tip}"),
            remote,
            &format!(":refs/heads/{branch}"),
        ])
        .map(drop)
    }

    /// Record `pushed` as the last commit this clone pushed to the held
    /// branch `id` — in a local ref, which no push of the branch sends.
    pub fn mark_held(&self, id: &str, pushed: &str) -> Result<(), VcsError> {
        self.set_ref(&format!("{HELD_MARKS}/{id}"), pushed)
    }

    /// Forget the held branch `id`.
    pub fn unmark_held(&self, id: &str) -> Result<(), VcsError> {
        self.drop_ref(&format!("{HELD_MARKS}/{id}"))
    }

    /// The held branches this clone made: each id with the last commit this
    /// clone pushed to it.
    pub fn held_marks(&self) -> Result<Vec<(String, String)>, VcsError> {
        self.refs_under(HELD_MARKS)
    }

    /// Keep `commit` from being cleaned up, under a local ref named after it
    /// for somebody to look at. Returns the ref.
    pub fn set_aside(&self, commit: &str) -> Result<String, VcsError> {
        let name = format!("{SET_ASIDE}/{}", commit.get(..12).unwrap_or(commit));
        self.set_ref(&name, commit)?;
        Ok(name)
    }

    /// What [`Repo::set_aside`] kept and nobody has dealt with yet: each full
    /// ref name with its commit.
    pub fn all_set_aside(&self) -> Result<Vec<(String, String)>, VcsError> {
        Ok(self
            .refs_under(SET_ASIDE)?
            .into_iter()
            .map(|(id, commit)| (format!("{SET_ASIDE}/{id}"), commit))
            .collect())
    }

    pub(crate) fn drop_ref(&self, name: &str) -> Result<(), VcsError> {
        self.run(&["update-ref", "-d", name]).map(drop)
    }

    fn set_ref(&self, name: &str, commit: &str) -> Result<(), VcsError> {
        self.run(&["update-ref", name, commit]).map(drop)
    }

    /// The refs in a folder under `refs/dit/`: what follows the folder, and
    /// the commit.
    fn refs_under(&self, folder: &str) -> Result<Vec<(String, String)>, VcsError> {
        let out = self.run(&[
            "for-each-ref",
            "--format=%(refname:lstrip=3) %(objectname)",
            folder,
        ])?;
        Ok(out
            .lines()
            .filter_map(|line| line.split_once(' '))
            .map(|(id, commit)| (id.to_owned(), commit.to_owned()))
            .collect())
    }

    // -- merge machinery --------------------------------------------------------

    /// Files git considers unmerged right now (both-modified, add/add, …).
    pub fn unmerged_paths(&self) -> Result<Vec<PathBuf>, VcsError> {
        let mut fields = self.run_z(&["status", "--porcelain", "-z"])?.into_iter();
        let mut unmerged = Vec::new();
        // `XY <path>`; a rename or copy is followed by the path it came from.
        while let Some(entry) = fields.next() {
            let mut letters = entry.bytes();
            let x = letters.next().unwrap_or(b' ');
            let y = letters.next().unwrap_or(b' ');
            if matches!(x, b'R' | b'C') || matches!(y, b'R' | b'C') {
                fields.next();
            }
            if x == b'U' || y == b'U' || (x == b'A' && y == b'A') || (x == b'D' && y == b'D') {
                unmerged.push(PathBuf::from(entry.get(3..).unwrap_or_default()));
            }
        }
        Ok(unmerged)
    }

    /// A rebase is mid-flight (its state directory exists). The merge driver
    /// checks this to learn which temp file is which side.
    pub fn rebase_in_progress(&self) -> bool {
        self.in_progress() == Some("rebase")
    }

    /// Where git keeps this worktree's own files: its index, HEAD and state.
    pub(crate) fn git_dir(&self) -> Result<PathBuf, VcsError> {
        let usual = self.root.join(".git");
        if usual.is_dir() {
            return Ok(usual);
        }
        // A file here points a second worktree to its own directory.
        Ok(self.root.join(self.run(&["rev-parse", "--git-dir"])?))
    }

    /// What git is in the middle of here, if anything: its next commit would
    /// finish that, whoever makes it.
    pub fn in_progress(&self) -> Option<&'static str> {
        let git_dir = self.git_dir().ok()?;
        [
            ("rebase-merge", "rebase"),
            ("rebase-apply", "rebase"),
            ("MERGE_HEAD", "merge"),
            ("CHERRY_PICK_HEAD", "cherry-pick"),
            ("REVERT_HEAD", "revert"),
        ]
        .into_iter()
        .find_map(|(mark, what)| git_dir.join(mark).exists().then_some(what))
    }

    /// The lock git keeps on the index while it changes it, or left there when
    /// it was killed; `None` when the index is free.
    pub fn index_lock(&self) -> Option<PathBuf> {
        let lock = self.git_dir().ok()?.join("index.lock");
        lock.exists().then_some(lock)
    }

    /// What a killed git that ran between `from` and `until` left in the way:
    /// its lock on the index, and the copies it makes at the top of the tree
    /// for a merge driver (`.merge_file_XXXXXX`).
    ///
    /// Only an empty lock counts. git fills it before it waits for a person's
    /// editor or moves the branch, so a lock with content may belong to a
    /// commit somebody is still writing, or hold the only index that fits the
    /// branch. With such a lock nothing is reported at all.
    pub fn left_by_killed_git(&self, from: SystemTime, until: SystemTime) -> Vec<PathBuf> {
        let made_then = |file: &Path| {
            let made = std::fs::metadata(file).and_then(|m| m.modified());
            made.is_ok_and(|made| made >= from && made <= until)
        };
        let mut left = Vec::new();
        if let Some(lock) = self.index_lock() {
            if !(made_then(&lock) && std::fs::metadata(&lock).is_ok_and(|m| m.len() == 0)) {
                return left;
            }
            left.push(lock);
        }
        for entry in std::fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = entry.file_name();
            let copy = name.to_str().and_then(|n| n.strip_prefix(".merge_file_"));
            if copy.is_some_and(|x| x.len() == 6 && x.bytes().all(|b| b.is_ascii_alphanumeric()))
                && made_then(&entry.path())
            {
                left.push(entry.path());
            }
        }
        left
    }

    /// MERGE_HEAD while a merge is in progress.
    pub fn merge_head(&self) -> Option<String> {
        self.run(&["rev-parse", "--verify", "--quiet", "MERGE_HEAD"])
            .ok()
            .filter(|s| !s.is_empty())
    }

    /// Rebase the current branch onto `onto`. Conflict stops are reported as
    /// a state, never as an error — the repository stays mid-rebase for a
    /// human (or the UI) to finish.
    pub fn rebase(&self, onto: &str) -> Result<RebaseOutcome, VcsError> {
        if !self.is_clean()? {
            return Err(VcsError::DirtyWorktree(self.uncommitted()));
        }
        let out = Command::new("git")
            .args(["rebase", onto])
            .current_dir(&self.root)
            .output()
            .map_err(|_| VcsError::GitMissing)?;
        if out.status.success() {
            return Ok(RebaseOutcome::Clean);
        }
        let conflicted = self.unmerged_paths()?;
        if !conflicted.is_empty() {
            return Ok(RebaseOutcome::Conflicted(conflicted));
        }
        Err(VcsError::Git {
            args: format!("rebase {onto}"),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        })
    }

    /// The files that are not as in HEAD, for a person: the first ten.
    fn uncommitted(&self) -> String {
        let status = self.run(&["status", "--porcelain"]).unwrap_or_default();
        let files: Vec<&str> = status.lines().map(str::trim).collect();
        let more = match files.len().saturating_sub(10) {
            0 => String::new(),
            n => format!(" and {n} more"),
        };
        format!("{}{more}", files[..files.len().min(10)].join(", "))
    }

    /// Undo a stopped rebase: back on the branch, at the commit it had, with
    /// a clean tree. Edits made by hand in the stopped files are discarded.
    pub fn rebase_abort(&self) -> Result<(), VcsError> {
        self.run(&["rebase", "--abort"]).map(drop)
    }

    // -- merge driver installation -----------------------------------------------

    /// Register the frontmatter merge driver in this repository's local
    /// config. The driver command must be an ABSOLUTE path to the binary:
    /// git runs the command through a shell whose PATH differs between a
    /// terminal, a GUI app and a CI runner, and a driver that fails to start
    /// silently leaves "ours" as the merge result. Absolute is judged per
    /// platform — `/usr/local/bin/dit` on unix, `D:/bin/dit.exe` on Windows.
    pub fn configure_merge_driver(&self, driver_command: &str) -> Result<(), VcsError> {
        let binary = driver_command.split_whitespace().next().unwrap_or("");
        if !Path::new(binary).is_absolute() {
            return Err(VcsError::Git {
                args: "config merge.dit-md.driver".to_owned(),
                stderr: format!(
                    "the driver command must be an absolute path, got `{driver_command}`"
                ),
            });
        }
        self.run(&["config", "merge.dit-md.name", "DIT frontmatter-aware merge"])?;
        self.run(&["config", "merge.dit-md.driver", driver_command])?;
        Ok(())
    }

    /// True when a merge driver command is configured. Checked before any
    /// rebase or merge that would need it: discovering a missing driver
    /// after the fact is exactly the silent-data-loss scenario the driver
    /// exists to prevent.
    pub fn merge_driver_ready(&self) -> bool {
        match self.run(&["config", "--get", "merge.dit-md.driver"]) {
            Ok(cmd) => {
                !cmd.is_empty() && Path::new(cmd.split_whitespace().next().unwrap_or("")).exists()
            }
            Err(_) => false,
        }
    }
}

/// The oldest git this crate can drive: `git init --initial-branch`, which
/// every new workspace runs, arrived in git 2.28. Older versions fail there,
/// so `dit doctor` reports them before anything is written.
pub const MIN_GIT_VERSION: GitVersion = GitVersion {
    major: 2,
    minor: 28,
    patch: 0,
};

/// A git release number. Ordered numerically, so 2.9 sorts before 2.28.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct GitVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl GitVersion {
    /// Reads the output of `git --version`. Vendor suffixes — `(Apple
    /// Git-146)`, `.windows.1`, `.rc1` — are ignored; a missing patch
    /// number reads as 0.
    pub fn parse(text: &str) -> Option<GitVersion> {
        let number = text.trim().strip_prefix("git version ")?;
        let number = number.split_whitespace().next()?;
        let mut parts = number.split('.').map(|p| p.parse::<u32>());
        let major = parts.next()?.ok()?;
        let minor = parts.next()?.ok()?;
        let patch = parts.next().and_then(Result::ok).unwrap_or(0);
        Some(GitVersion {
            major,
            minor,
            patch,
        })
    }

    /// The version of the `git` on PATH.
    pub fn installed() -> Result<GitVersion, VcsError> {
        let out = Command::new("git")
            .arg("--version")
            .output()
            .map_err(|_| VcsError::GitMissing)?;
        let text = String::from_utf8_lossy(&out.stdout);
        GitVersion::parse(&text).ok_or_else(|| VcsError::Git {
            args: "--version".to_owned(),
            stderr: format!("unrecognised version string `{}`", text.trim()),
        })
    }
}

impl std::fmt::Display for GitVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

fn run_in(dir: &Path, args: &[&str]) -> Result<(), VcsError> {
    // `git init <new-subdir>` and friends: the directory may not exist yet,
    // and spawning a process with a missing cwd fails before git ever runs.
    std::fs::create_dir_all(dir).map_err(|e| VcsError::Git {
        args: args.join(" "),
        stderr: format!("cannot create {}: {e}", dir.display()),
    })?;
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(|_| VcsError::GitMissing)?;
    if out.status.success() {
        Ok(())
    } else {
        Err(VcsError::Git {
            args: args.join(" "),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        })
    }
}
