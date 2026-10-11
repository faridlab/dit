//! What arrived (ADR 0036): the changes other actors made between a commit
//! and HEAD, and what became ready because of them. Derived on request from
//! git and the index — nothing here is stored (invariant 5).

use std::collections::HashSet;
use std::time::{Duration, Instant};

use dit_model::{Gate, IssueId, StoredFieldEvent};
use dit_store::atomic;
use dit_vcs::{SyncOptions, SyncReport, VcsError};

use crate::coordination::ReadyIssue;
use crate::{Dit, DitError};

/// Above this many commits, arrivals are counted rather than listed: a
/// machine back from a week offline wants "a lot happened", not a wall.
pub const ARRIVALS_LIST_LIMIT: usize = 200;

/// One field another actor changed in the range, folded from where it was
/// before the range to where it is at its end.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrivedChange {
    pub issue: IssueId,
    pub number: Option<u32>,
    pub title: String,
    pub field: String,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub author: String,
    pub commit: String,
}

/// A comment another actor added in the range.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrivedComment {
    pub issue: IssueId,
    pub number: Option<u32>,
    pub title: String,
    pub comment: IssueId,
    pub author: String,
    pub body: String,
}

/// Everything that arrived in `since..head`, grouped for a reader.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Arrivals {
    pub since: String,
    pub head: String,
    /// Commits in the range, including ones carrying nothing listed here.
    pub commits: usize,
    /// `since` is not in this history (rewritten, or never seen): nothing
    /// is listed, and the reader should refetch whatever it shows.
    pub reset: bool,
    /// More than [`ARRIVALS_LIST_LIMIT`] commits: counted, not listed.
    pub truncated: bool,
    pub created: Vec<ArrivedChange>,
    pub finished: Vec<ArrivedChange>,
    pub claims: Vec<ArrivedChange>,
    pub changes: Vec<ArrivedChange>,
    pub comments: Vec<ArrivedComment>,
    /// Issues ready now because a blocker finished in the range.
    pub now_ready: Vec<ReadyIssue>,
}

impl Arrivals {
    /// True when nothing worth telling anyone arrived.
    pub fn is_empty(&self) -> bool {
        self.created.is_empty()
            && self.finished.is_empty()
            && self.claims.is_empty()
            && self.changes.is_empty()
            && self.comments.is_empty()
            && self.now_ready.is_empty()
    }
}

impl Dit {
    /// What actors other than `me` changed between `since` and HEAD — on
    /// this machine or arriving from another. Each field is folded to where
    /// it was before the range and where it is at its end; `updated` and
    /// `claimed_at` move with every write and are left out.
    pub fn arrivals(&self, since: &str, me: Option<&str>) -> Result<Arrivals, DitError> {
        let head = self.repo.head()?;
        let mut out = Arrivals {
            since: since.to_owned(),
            head: head.clone(),
            ..Arrivals::default()
        };
        if since == head {
            return Ok(out);
        }
        if !self.repo.has_commit(since) || !self.repo.is_ancestor(since, &head) {
            out.reset = true;
            return Ok(out);
        }
        let commits = self.repo.commits_between(since, &head)?;
        out.commits = commits.len();
        if commits.len() > ARRIVALS_LIST_LIMIT {
            out.truncated = true;
            return Ok(out);
        }
        let not_mine = |author: &str| me != Some(author);

        // Fold per (issue, field), keeping the order things first moved in.
        let mut folded: Vec<StoredFieldEvent> = Vec::new();
        let mut created: HashSet<String> = HashSet::new();
        for event in self.index.field_events_in_commits(&commits)? {
            if !not_mine(&event.author) || matches!(event.field.as_str(), "updated" | "claimed_at")
            {
                continue;
            }
            if event.field == "created" && event.old_value.is_none() {
                created.insert(event.issue_id.clone());
            }
            match folded
                .iter_mut()
                .find(|f| f.issue_id == event.issue_id && f.field == event.field)
            {
                Some(f) => {
                    f.new_value = event.new_value;
                    f.author = event.author;
                    f.commit_sha = event.commit_sha;
                }
                None => folded.push(event),
            }
        }

        for event in folded {
            let is_new = created.contains(&event.issue_id);
            // A new issue's title, type, status… are the issue, not changes
            // to it. Who took it is still news.
            if is_new && !matches!(event.field.as_str(), "created" | "claimed_by") {
                continue;
            }
            if !is_new && event.old_value == event.new_value {
                continue; // moved and moved back
            }
            let Some(change) = self.arrived_change(event)? else {
                continue; // the issue is gone at HEAD
            };
            let bucket = match change.field.as_str() {
                "created" => &mut out.created,
                "claimed_by" => &mut out.claims,
                "status" if self.is_done_status(change.new_value.as_deref()) => &mut out.finished,
                _ => &mut out.changes,
            };
            bucket.push(change);
        }

        for path in self.repo.added_paths(since, &head)? {
            if !(path.contains("/comments/") && path.ends_with(".md")) {
                continue;
            }
            let Some(text) = self.repo.show_text(&format!("{head}:{path}")) else {
                continue;
            };
            let Ok(comment) = dit_parse::parse_comment(&text) else {
                continue;
            };
            if !not_mine(&comment.author) {
                continue;
            }
            let Some(issue) = self.issue_owning(&path)? else {
                continue;
            };
            let Some(indexed) = self.get(issue.as_str())? else {
                continue;
            };
            out.comments.push(ArrivedComment {
                issue,
                number: indexed.issue.number,
                title: indexed.issue.title,
                comment: comment.id,
                author: comment.author,
                body: comment.body,
            });
        }

        let finished: HashSet<IssueId> = out.finished.iter().map(|c| c.issue).collect();
        if !finished.is_empty() {
            out.now_ready = self
                .ready(None, None)?
                .into_iter()
                .filter(|r| {
                    r.issue
                        .issue
                        .blocked_by
                        .iter()
                        .any(|b| finished.contains(b))
                })
                .collect();
        }
        Ok(out)
    }

    fn arrived_change(&self, event: StoredFieldEvent) -> Result<Option<ArrivedChange>, DitError> {
        let Ok(issue) = IssueId::parse(&event.issue_id) else {
            return Ok(None);
        };
        let Some(indexed) = self.get(issue.as_str())? else {
            return Ok(None);
        };
        Ok(Some(ArrivedChange {
            issue,
            number: indexed.issue.number,
            title: indexed.issue.title,
            field: event.field,
            old_value: event.old_value,
            new_value: event.new_value,
            author: event.author,
            commit: event.commit_sha,
        }))
    }

    /// The status completes an issue — the readiness gate's `terminal`, so
    /// an exit like `cancelled` is not reported as finished work, and the
    /// workspace's own word for done is used, never a hardcoded `done`.
    fn is_done_status(&self, status: Option<&str>) -> bool {
        status.is_some_and(|s| self.workflow.gate_statuses(&Gate::Terminal).contains(&s))
    }

    // -- waiting ------------------------------------------------------------------

    /// Block until `what` holds, syncing on the way unless another process
    /// on this machine already does (ADR 0036). Level-triggered: a condition
    /// that already holds returns at once, so nothing that happened before
    /// the call is missed. A conflict ends the wait — it is the news.
    pub fn wait(
        &mut self,
        what: &WaitFor,
        opts: &WaitOptions,
        on_tick: &mut dyn FnMut(&WaitTick),
    ) -> Result<WaitOutcome, DitError> {
        if let WaitFor::Issue {
            status: Some(status),
            ..
        } = what
        {
            if self.workflow.status(status).is_none() {
                return Err(DitError::Refuse(format!(
                    "the workflow has no status `{status}` — `dit workflow lanes` and \
                     .dit/schema/workflow.yaml list the ones it has"
                )));
            }
        }
        let start = self.repo.head()?;
        let started = Instant::now();
        let mut next_sync = started;
        loop {
            // Another process on this machine may have committed; reads
            // answer from the index, so bring it up to HEAD first.
            self.catch_up()?;
            if self.holds(what)? {
                let arrivals = self.arrivals(&start, opts.me.as_deref())?;
                return Ok(WaitOutcome::Met { arrivals });
            }
            let remaining = opts.timeout.map(|t| t.saturating_sub(started.elapsed()));
            if remaining == Some(Duration::ZERO) {
                let arrivals = self.arrivals(&start, opts.me.as_deref())?;
                return Ok(WaitOutcome::TimedOut { arrivals });
            }
            if Instant::now() >= next_sync {
                next_sync = Instant::now() + opts.every;
                if let Some(report) = self.wait_tick(opts, on_tick)? {
                    let arrivals = self.arrivals(&start, opts.me.as_deref())?;
                    return Ok(WaitOutcome::NeedsHuman { report, arrivals });
                }
                continue;
            }
            let nap = LOCAL_POLL
                .min(opts.every)
                .min(next_sync.saturating_duration_since(Instant::now()));
            std::thread::sleep(remaining.map_or(nap, |r| nap.min(r)));
        }
    }

    /// Does `what` hold now? Answered from the index, like every read.
    pub fn holds(&self, what: &WaitFor) -> Result<bool, DitError> {
        Ok(match what {
            WaitFor::Ready { lane } => !self.ready(lane.as_deref(), None)?.is_empty(),
            WaitFor::Inbox { lane } => !self.inbox(lane.as_deref())?.is_empty(),
            WaitFor::Issue { id, status } => {
                let gate = status.clone().map_or(Gate::Terminal, Gate::Until);
                match self.get(id.as_str())? {
                    Some(indexed) => self
                        .workflow
                        .gate_statuses(&gate)
                        .contains(&indexed.issue.status.as_str()),
                    None => false,
                }
            }
        })
    }

    /// One sync on behalf of a waiter. Returns the report when it stopped on
    /// a conflict; every other way a sync can come up short — offline, a
    /// stray file, a writer mid-commit — is a tick to report, not a reason
    /// to stop waiting.
    fn wait_tick(
        &mut self,
        opts: &WaitOptions,
        on_tick: &mut dyn FnMut(&WaitTick),
    ) -> Result<Option<SyncReport>, DitError> {
        if !self.repo.has_remote(&opts.remote) {
            return Ok(None);
        }
        let stamp = self.store.layout().cache_dir().join(SYNC_STAMP);
        if someone_else_syncs(&stamp, opts.every) {
            on_tick(&WaitTick::Deferred(
                "another process is syncing this workspace".to_owned(),
            ));
            return Ok(None);
        }
        let result = self.sync(SyncOptions {
            remote: opts.remote.clone(),
            branch: opts.branch.clone(),
            ..SyncOptions::default()
        });
        stamp_sync(&stamp);
        match result {
            Ok(report) if !report.needs_human.is_empty() => Ok(Some(report)),
            Ok(report) => {
                on_tick(&WaitTick::Synced {
                    pulled: report.pulled,
                    pushed: report.pushed,
                });
                Ok(None)
            }
            Err(DitError::Busy { held_by }) => {
                on_tick(&WaitTick::Deferred(format!("busy: {held_by}")));
                Ok(None)
            }
            Err(DitError::Vcs(VcsError::DirtyWorktree(files))) => {
                on_tick(&WaitTick::Deferred(format!(
                    "the working tree has uncommitted changes ({files}) — commit or remove them \
                     so this machine can sync"
                )));
                Ok(None)
            }
            Err(DitError::Vcs(e @ VcsError::Git { .. })) => {
                on_tick(&WaitTick::Deferred(format!("offline or unreachable: {e}")));
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }
}

/// How often a waiter looks at the local HEAD between syncs — what another
/// session on this machine committed shows up within this.
const LOCAL_POLL: Duration = Duration::from_secs(1);

/// The cache file a syncing process stamps, so others on the machine leave
/// the syncing to it (ADR 0036). Disposable, like everything in the cache.
const SYNC_STAMP: &str = "sync.json";

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Another live process stamped a sync within two of our intervals.
fn someone_else_syncs(stamp: &std::path::Path, every: Duration) -> bool {
    let Ok(text) = std::fs::read_to_string(stamp) else {
        return false;
    };
    let Ok(stamp) = serde_json::from_str::<serde_json::Value>(&text) else {
        return false;
    };
    let (Some(pid), Some(at)) = (stamp["pid"].as_u64(), stamp["at"].as_u64()) else {
        return false;
    };
    let window = (every * 2).as_secs().max(1);
    pid != u64::from(std::process::id()) && at.saturating_add(window) >= now_secs()
}

fn stamp_sync(path: &std::path::Path) {
    // `{"pid": …, "at": seconds since the epoch}`. Best effort: without the
    // stamp, a second waiter syncs as well — slower, never wrong.
    let stamp = serde_json::json!({ "pid": std::process::id(), "at": now_secs() });
    let _ = atomic::write(path, &stamp.to_string());
}

/// What a waiter waits for.
#[derive(Debug, Clone, PartialEq)]
pub enum WaitFor {
    /// `dit ready` (for the lane) is not empty.
    Ready { lane: Option<String> },
    /// The issue reached `status` or later, or the terminal status.
    Issue { id: IssueId, status: Option<String> },
    /// A thread waits on the lane.
    Inbox { lane: Option<String> },
}

/// How a waiter waits.
#[derive(Debug, Clone)]
pub struct WaitOptions {
    /// Between syncs.
    pub every: Duration,
    /// Give up after this long; `None` waits for as long as it takes.
    pub timeout: Option<Duration>,
    /// The waiter's actor: its own writes are not news.
    pub me: Option<String>,
    pub remote: String,
    pub branch: String,
}

impl Default for WaitOptions {
    fn default() -> Self {
        WaitOptions {
            every: Duration::from_secs(15),
            timeout: None,
            me: None,
            remote: "origin".to_owned(),
            branch: "main".to_owned(),
        }
    }
}

/// How a wait ended. Each carries what arrived while waiting.
#[derive(Debug, Clone, PartialEq)]
pub enum WaitOutcome {
    Met {
        arrivals: Arrivals,
    },
    /// A sync stopped on files a human must resolve.
    NeedsHuman {
        report: SyncReport,
        arrivals: Arrivals,
    },
    TimedOut {
        arrivals: Arrivals,
    },
}

/// What one sync attempt during a wait came to, for a caller to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WaitTick {
    Synced {
        pulled: usize,
        pushed: usize,
    },
    /// The sync did not run or did not finish, and why; the wait goes on.
    Deferred(String),
}
