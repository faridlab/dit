//! The optimistic sync loop: fetch, rebase onto the remote, push, retry when
//! the push loses a race.
//!
//! A conflict during the rebase is a *state*, reported on `SyncReport` — not
//! an `Err`. Callers that treat conflicts as failures end up hiding them,
//! and a hidden conflict is how someone else's work gets committed away.

use std::path::PathBuf;
use std::time::Duration;

use crate::git::{RebaseOutcome, Repo, VcsError};
use crate::remote::RemoteFailure;

/// What one auto-resolved field looked like before and after.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldResolution {
    pub path: String,
    pub summary: String,
}

/// One file that needs a human before sync can finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictInfo {
    pub path: PathBuf,
    pub detail: String,
}

/// The outcome of a sync. Never an error for "we got conflicts".
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SyncReport {
    pub pulled: usize,
    pub pushed: usize,
    pub auto_resolved: Vec<FieldResolution>,
    pub needs_human: Vec<ConflictInfo>,
    /// Set when the sync undid its rebase and set the unpushed commits aside
    /// on a branch of the remote ([`OnConflict::Hold`]).
    pub held: Option<HeldCommits>,
    /// Things a `Hold` sync did that somebody may look for later, as
    /// sentences for the log.
    pub notices: Vec<String>,
}

/// What a sync does when its rebase stops on a conflict.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OnConflict {
    /// Leave the rebase stopped for the person at this clone.
    #[default]
    Stop,
    /// Undo the rebase and publish the unpushed commits on a held branch
    /// (ADR 0040): for a clone nobody sits at.
    Hold,
}

/// The unpushed commits a `Hold` sync set aside on a branch of the remote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldCommits {
    /// `dit-held/` and the start of the oldest unpushed commit's id.
    pub branch: String,
    /// How many commits wait.
    pub commits: usize,
    /// The files the rebase stopped on.
    pub paths: Vec<PathBuf>,
    /// Why the branch on the remote does not have all of them: a plain
    /// sentence, then git's own words. `None` when it has.
    pub push_error: Option<String>,
}

/// Held branches are named after this and the oldest commit they hold.
const HELD_PREFIX: &str = "dit-held/";

/// Tuning knobs for the sync loop.
pub struct SyncOptions {
    pub remote: String,
    pub branch: String,
    /// How many times a rejected push is retried after re-rebasing.
    pub max_retries: usize,
    /// Base delay between retries; doubled each round. Tests pass zero.
    pub retry_delay: Duration,
    /// Runs between fetch and push. Production leaves it `None`; tests use
    /// it to simulate the remote moving in the middle of a sync.
    pub after_fetch: Option<Box<dyn FnMut() + Send>>,
    pub on_conflict: OnConflict,
    /// What the caller's previous `Hold` sync held. While the oldest
    /// unpushed commit is the same, another rebase would stop in the same
    /// place, so none is tried.
    pub last_held: Option<HeldCommits>,
}

// The test hook is a closure, which has no useful debug form — report only
// whether one is installed.
impl std::fmt::Debug for SyncOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyncOptions")
            .field("remote", &self.remote)
            .field("branch", &self.branch)
            .field("max_retries", &self.max_retries)
            .field("retry_delay", &self.retry_delay)
            .field("after_fetch", &self.after_fetch.is_some())
            .field("on_conflict", &self.on_conflict)
            .field("last_held", &self.last_held)
            .finish()
    }
}

impl Default for SyncOptions {
    fn default() -> SyncOptions {
        SyncOptions {
            remote: "origin".to_owned(),
            branch: "main".to_owned(),
            max_retries: 5,
            retry_delay: Duration::from_millis(100),
            after_fetch: None,
            on_conflict: OnConflict::Stop,
            last_held: None,
        }
    }
}

/// Fetch the remote, replay local commits on top of it, push. If the push is
/// rejected because the remote moved again, the whole cycle repeats, up to
/// `max_retries` times.
pub fn sync(repo: &Repo, opts: &mut SyncOptions) -> Result<SyncReport, VcsError> {
    sync_guarded(repo, opts, || Ok(()))
}

/// [`sync`], taking `guard` around each rebase and dropping it as soon as the
/// rebase is over. The caller passes its workspace lock here: a rebase
/// rewrites the working tree and must not run under a writer, while fetch
/// and push touch only refs and may run beside one.
pub fn sync_guarded<G>(
    repo: &Repo,
    opts: &mut SyncOptions,
    mut guard: impl FnMut() -> Result<G, VcsError>,
) -> Result<SyncReport, VcsError> {
    let mut report = SyncReport::default();

    // A workspace with no remote is a plain local repository: nothing to
    // fetch, nothing to push, and definitely nothing to fail.
    if !repo.has_remote(&opts.remote) {
        return Ok(report);
    }

    let hold = opts.on_conflict == OnConflict::Hold;
    if hold && repo.rebase_in_progress() {
        let _held = guard()?;
        undo_stopped_rebase(repo, opts, &mut report)?;
    }

    let mut attempts = 0usize;
    loop {
        repo.fetch(&opts.remote, &opts.branch)?;

        let behind = repo.behind_count(&opts.remote, &opts.branch)?;
        if behind > 0 {
            // Rebasing YAML issue files line-by-line with git's default
            // merge is precisely the corruption this workspace exists to
            // prevent, so refuse rather than proceed half-protected.
            if !repo.merge_driver_ready() {
                return Err(VcsError::MergeDriverNotConfigured);
            }
            if let Some(paths) = known_collision(repo, opts)? {
                return publish_held(repo, opts, report, paths);
            }
            let held = guard()?;
            let outcome = repo.rebase(&format!("{}/{}", opts.remote, opts.branch));
            // Whatever stopped it, nobody is at this clone to finish it, and
            // no writer may find it stopped.
            if hold && !matches!(outcome, Ok(RebaseOutcome::Clean)) && repo.rebase_in_progress() {
                repo.rebase_abort()?;
            }
            drop(held);
            match outcome? {
                RebaseOutcome::Clean => report.pulled += behind,
                RebaseOutcome::Conflicted(paths) if hold => {
                    return publish_held(repo, opts, report, paths);
                }
                RebaseOutcome::Conflicted(paths) => {
                    report.needs_human = paths
                        .into_iter()
                        .map(|path| ConflictInfo {
                            detail: "both sides changed this file; conflict markers are in place"
                                .to_owned(),
                            path,
                        })
                        .collect();
                    // The repository stays mid-rebase on purpose: that state
                    // is what a human (or the resolve flow) picks up.
                    return Ok(report);
                }
            }
        }

        if let Some(hook) = opts.after_fetch.as_mut() {
            hook();
        }

        let to_push = repo
            .rev_list_count(&format!("{}/{}..HEAD", opts.remote, opts.branch))
            .unwrap_or(0);
        match repo.push(&opts.remote, &opts.branch) {
            Ok(()) => {
                report.pushed = to_push;
                if hold {
                    release_held(repo, opts, &mut report);
                }
                return Ok(report);
            }
            Err(_) if attempts < opts.max_retries && to_push > 0 => {
                // The remote moved between our fetch and our push. Refetch,
                // rebase, try again — with the driver check enforced on the
                // next loop round.
                attempts += 1;
                std::thread::sleep(opts.retry_delay * (1 << attempts.min(4)));
                continue;
            }
            Err(e) => return Err(e),
        }
    }
}

/// Undo a rebase an earlier run left stopped. The caller holds the guard.
/// Commits made on top of it — a save after somebody marked the files
/// resolved — are not on the branch, so a local ref keeps them.
fn undo_stopped_rebase(
    repo: &Repo,
    opts: &SyncOptions,
    report: &mut SyncReport,
) -> Result<(), VcsError> {
    // Whoever held the guard before may have finished it.
    if !repo.rebase_in_progress() {
        return Ok(());
    }
    let stopped_at = repo.head()?;
    if !repo.is_ancestor(&stopped_at, &format!("{}/{}", opts.remote, opts.branch)) {
        let kept = format!("refs/dit/undone/{}", short(&stopped_at));
        repo.git(&["update-ref", &kept, &stopped_at])?;
        report.notices.push(format!(
            "undid a rebase that was stopped halfway; the commits made on it are kept as `{kept}`"
        ));
    }
    repo.rebase_abort()
}

/// The files the previous sync stopped on, when a rebase would stop there
/// again: the same commit is still the oldest one the remote does not have.
fn known_collision(repo: &Repo, opts: &SyncOptions) -> Result<Option<Vec<PathBuf>>, VcsError> {
    let (OnConflict::Hold, Some(last)) = (opts.on_conflict, opts.last_held.as_ref()) else {
        return Ok(None);
    };
    let oldest = repo.oldest_unpushed(&opts.remote, &opts.branch)?;
    Ok(oldest
        .is_some_and(|c| last.branch == format!("{HELD_PREFIX}{}", short(&c)))
        .then(|| last.paths.clone()))
}

/// Put the unpushed commits on their held branch and report them as held. A
/// push that fails is part of the report: the commits are safe here, and the
/// next sync tries again.
fn publish_held(
    repo: &Repo,
    opts: &SyncOptions,
    mut report: SyncReport,
    paths: Vec<PathBuf>,
) -> Result<SyncReport, VcsError> {
    // Read once: a save may land while this runs, and what is recorded has
    // to be what was pushed.
    let head = repo.head()?;
    let oldest = repo
        .oldest_unpushed(&opts.remote, &opts.branch)?
        .unwrap_or_else(|| head.clone());
    let id = short(&oldest);
    let branch = format!("{HELD_PREFIX}{id}");
    let push_error = push_held(repo, opts, id, &branch, &head).err();
    report.needs_human = paths
        .iter()
        .map(|path| ConflictInfo {
            path: path.clone(),
            detail: "changed here and on the remote; this clone keeps its own version until the \
                     held branch is merged"
                .to_owned(),
        })
        .collect();
    report.held = Some(HeldCommits {
        commits: repo.rev_list_count(&format!("{}/{}..{head}", opts.remote, opts.branch))?,
        branch,
        paths,
        push_error: push_error.as_ref().map(why_not_pushed),
    });
    Ok(report)
}

/// Push `head` to the held branch and record it, unless the branch has it
/// already. The record is what the remote took, never what was only tried:
/// [`release_held`] decides by it whether the branch is this clone's alone.
fn push_held(
    repo: &Repo,
    opts: &SyncOptions,
    id: &str,
    branch: &str,
    head: &str,
) -> Result<(), VcsError> {
    let sent = repo
        .held_marks()?
        .iter()
        .any(|(held, pushed)| held == id && pushed == head);
    // A forge can delete a branch when its pull request is closed.
    if sent && !matches!(repo.remote_tip(&opts.remote, branch), Ok(None)) {
        return Ok(());
    }
    repo.push_commit_to(&opts.remote, head, branch)?;
    // Without the record the next sync pushes again, which changes nothing.
    let _ = repo.mark_held(id, head);
    Ok(())
}

/// Why a held branch did not reach the remote: a sentence for a person, then
/// git's own words.
fn why_not_pushed(error: &VcsError) -> String {
    let why = match error {
        VcsError::Git { stderr, .. } if stderr.contains("! [rejected]") => {
            "someone else added changes to that branch, and they are never overwritten"
        }
        _ => error
            .remote_failure()
            .unwrap_or(RemoteFailure::Unrecognised)
            .explain(),
    };
    format!("{why}\n{error}")
}

/// Everything here is on the remote's branch now: delete the held branches
/// this clone made. Best effort — a branch that stays costs a look.
///
/// Never with somebody else's commits on it: the tip has to be part of the
/// remote's branch already, or be the commit this clone itself pushed last.
/// The deletion names that tip, so a push in between makes the remote refuse
/// and the next sync looks again.
fn release_held(repo: &Repo, opts: &SyncOptions, report: &mut SyncReport) {
    let main = format!("{}/{}", opts.remote, opts.branch);
    for (id, pushed) in repo.held_marks().unwrap_or_default() {
        let branch = format!("{HELD_PREFIX}{id}");
        let Ok(tip) = repo.remote_tip(&opts.remote, &branch) else {
            continue;
        };
        if let Some(tip) = tip {
            if tip == pushed || repo.is_ancestor(&tip, &main) {
                if repo
                    .delete_remote_branch_at(&opts.remote, &branch, &tip)
                    .is_err()
                {
                    continue;
                }
            } else {
                report.notices.push(format!(
                    "the branch `{branch}` stays on the forge: it has commits that are not in \
                     `{}` and are not from this server",
                    opts.branch
                ));
            }
        }
        let _ = repo.unmark_held(&id);
    }
}

/// The start of a commit id, as held branches and kept refs are named.
fn short(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}
