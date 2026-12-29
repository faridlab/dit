//! What arrived (ADR 0036): the changes other actors made between a commit
//! and HEAD, and what became ready because of them. Derived on request from
//! git and the index — nothing here is stored (invariant 5).

use std::collections::HashSet;
use std::time::{Duration, Instant};

use dit_model::{Gate, IssueId, StoredFieldEvent};
use dit_vcs::{ConflictInfo, HeldCommits, OnConflict, SyncReport};

use crate::coordination::ReadyIssue;
use crate::sync_loop::{sync_once, SyncState};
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

/// A page another actor added in the range — a decision, a digest, any
/// document. The kind and title are read from the page's frontmatter.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrivedDoc {
    pub path: String,
    /// The page's `kind:` (`adr`, `digest`, `prd`, …), or `page` when it
    /// carries none.
    pub kind: String,
    /// The page's `title:`, or its file name.
    pub title: String,
    pub author: String,
    /// For a decision: the issues it applies to, as `#N` / short refs, from
    /// the links the page itself makes.
    pub applies_to: Vec<String>,
}

/// A digest whose source changed in the range: the page now describes a
/// past version of what it digests.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrivedStaleDigest {
    pub page: String,
    pub source: String,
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
    /// Pages another actor added — decisions and digests are news the issue
    /// fields do not carry (proposal Part 2, N4.9).
    pub docs: Vec<ArrivedDoc>,
    /// Digests whose source changed in the range, so they now describe a
    /// past version.
    pub stale_digests: Vec<ArrivedStaleDigest>,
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
            && self.docs.is_empty()
            && self.stale_digests.is_empty()
            && self.now_ready.is_empty()
    }

    /// How many items the reader will see, for the brief's one line.
    pub fn count(&self) -> usize {
        self.created.len()
            + self.finished.len()
            + self.claims.len()
            + self.changes.len()
            + self.comments.len()
            + self.docs.len()
            + self.stale_digests.len()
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
        // Only a commit id goes to git: `since` may come from a browser, and
        // a revision expression — or a leading `-` — is not one.
        let is_commit_id =
            (4..=64).contains(&since.len()) && since.bytes().all(|b| b.is_ascii_hexdigit());
        if !is_commit_id || !self.repo.has_commit(since) || !self.repo.is_ancestor(since, &head) {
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

        // Pages another actor added — decisions and digests included. The
        // kind and title come from the page itself, so a workspace's own
        // document kinds arrive by their names.
        for (author, path) in self.repo.added_by_authors(since, &head)? {
            if !not_mine(&author) || !path.starts_with("docs/") || !path.ends_with(".md") {
                continue;
            }
            let Some(text) = self.repo.show_text(&format!("{head}:{path}")) else {
                continue;
            };
            let Ok(page) = dit_parse::Document::parse(&text) else {
                continue;
            };
            let fallback = path
                .rsplit('/')
                .next()
                .unwrap_or(&path)
                .trim_end_matches(".md")
                .to_owned();
            let kind = page
                .get_str("kind")
                .flatten()
                .unwrap_or_else(|| "page".into());
            // A decision says what it governs: the issues it links become its
            // applies-to, so an arrival answers "does this change my work?".
            let applies_to = if kind == "adr" {
                self.index
                    .links_from_doc(&path)?
                    .into_iter()
                    .filter_map(|l| {
                        let hit = self.get(&l.target).ok().flatten()?;
                        Some(match hit.issue.number {
                            Some(n) => format!("#{n}"),
                            None => hit.issue.id.short_ref().as_str().to_owned(),
                        })
                    })
                    .collect()
            } else {
                Vec::new()
            };
            out.docs.push(ArrivedDoc {
                path,
                kind,
                title: page.get_str("title").flatten().unwrap_or(fallback),
                author,
                applies_to,
            });
        }

        // A digest whose source changed in the range is stale news: the page
        // describes a past version of what it digests. Only a source inside
        // the repository can be seen moving; one outside it never matches.
        let changed = self.repo.changed_paths(since, &head)?;
        if !changed.is_empty() {
            for entry in self.list_docs() {
                let Ok(text) = self.read_doc(entry.path.as_str()) else {
                    continue;
                };
                for (_line, digest) in dit_parse::digest::digests(&text) {
                    if digest.hash.is_some() && changed.contains(&digest.source) {
                        out.stale_digests.push(ArrivedStaleDigest {
                            page: entry.path.as_str().to_owned(),
                            source: digest.source,
                        });
                    }
                }
            }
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

    /// Arrivals narrowed to one lane: the issues that moved in it — pages
    /// and digests belong to no lane and are left out.
    pub fn arrivals_for_lane(
        &self,
        since: &str,
        me: Option<&str>,
        lane: &str,
    ) -> Result<Arrivals, DitError> {
        let mut out = self.arrivals(since, me)?;
        let in_lane = |id: &IssueId| {
            self.get(id.as_str())
                .ok()
                .flatten()
                .is_some_and(|h| h.issue.lane.as_deref() == Some(lane))
        };
        out.created.retain(|c| in_lane(&c.issue));
        out.finished.retain(|c| in_lane(&c.issue));
        out.claims.retain(|c| in_lane(&c.issue));
        out.changes.retain(|c| in_lane(&c.issue));
        out.comments.retain(|c| in_lane(&c.issue));
        out.now_ready
            .retain(|r| r.issue.issue.lane.as_deref() == Some(lane));
        out.docs.clear();
        out.stale_digests.clear();
        Ok(out)
    }

    /// Arrivals narrowed to one issue: what moved around it alone.
    pub fn arrivals_for_issue(
        &self,
        since: &str,
        me: Option<&str>,
        id: &IssueId,
    ) -> Result<Arrivals, DitError> {
        let mut out = self.arrivals(since, me)?;
        let is_it = |other: &IssueId| other == id;
        out.created.retain(|c| is_it(&c.issue));
        out.finished.retain(|c| is_it(&c.issue));
        out.claims.retain(|c| is_it(&c.issue));
        out.changes.retain(|c| is_it(&c.issue));
        out.comments.retain(|c| is_it(&c.issue));
        out.now_ready.retain(|r| &r.issue.issue.id == id);
        out.docs.clear();
        out.stale_digests.clear();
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

    /// One sync on behalf of a waiter. Returns the report when a rebase
    /// stopped on a conflict; every other way a sync can come up short —
    /// offline, a stray file, a writer mid-commit — is a tick to report, not
    /// a reason to stop waiting.
    fn wait_tick(
        &mut self,
        opts: &WaitOptions,
        on_tick: &mut dyn FnMut(&WaitTick),
    ) -> Result<Option<SyncReport>, DitError> {
        let (every, stop, now) = (opts.every, OnConflict::Stop, std::time::SystemTime::now());
        match sync_once(self, &opts.remote, &opts.branch, every, stop, None, now)? {
            SyncState::NoRemote => {}
            SyncState::Synced { pulled, pushed } => {
                on_tick(&WaitTick::Synced { pulled, pushed });
            }
            // A waiter never asks for a hold, so `Held` cannot come here; it
            // would mean the same: a person is needed.
            SyncState::NeedsHuman(paths) | SyncState::Held(HeldCommits { paths, .. }, _) => {
                return Ok(Some(SyncReport {
                    needs_human: paths
                        .into_iter()
                        .map(|path| ConflictInfo {
                            path,
                            detail: "both sides changed this file; conflict markers are in place"
                                .to_owned(),
                        })
                        .collect(),
                    ..SyncReport::default()
                }));
            }
            state => on_tick(&WaitTick::Deferred(state.detail())),
        }
        Ok(None)
    }
}

/// How often a waiter looks at the local HEAD between syncs — what another
/// session on this machine committed shows up within this.
const LOCAL_POLL: Duration = Duration::from_secs(1);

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
