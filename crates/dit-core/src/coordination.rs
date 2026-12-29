//! Coordination between parallel actors (ADR 0015): lanes and their inbox,
//! derived readiness and the proof that gates it (ADR 0024), claims, setting
//! up the coordination plane in `workflow.yaml`, and sync with the remote.
//! Readiness and the inbox are computed at read time from the index; a claim
//! is the only coordination fact that is written.

use std::collections::HashSet;

use dit_index::IndexedIssue;
use dit_model::{
    claim_liveness, ClaimLiveness, ClearableField, Comment, FieldPatch, Gate, Issue, IssueId,
    Readiness, Workflow,
};
use dit_store::atomic;
use dit_vcs::{SyncOptions, SyncReport, VcsError};
use time::OffsetDateTime;

use crate::{acquire_lock_waiting, rel_to_root, Dit, DitError, ReindexMode, SYNC_HOLDER};

impl Dit {
    /// Lanes in use across the data, registry order first, then any
    /// free-form lanes alphabetically, Unlaned last (ADR 0019). A lane
    /// "in use" is any non-empty `lane:` value on any issue.
    pub fn lane_counts(&self) -> Result<Vec<(String, usize)>, DitError> {
        let mut counts: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        for hit in self.all_issues()? {
            if let Some(lane) = hit.issue.lane.as_deref().filter(|l| !l.is_empty()) {
                *counts.entry(lane.to_owned()).or_default() += 1;
            }
        }
        let registry: Vec<String> = self.workflow.lanes.iter().map(|l| l.id.clone()).collect();
        let mut out: Vec<(String, usize)> = Vec::new();
        let mut remaining = counts.clone();
        for id in registry {
            if let Some(n) = remaining.remove(&id) {
                out.push((id, n));
            }
        }
        let mut rest: Vec<(String, usize)> = remaining.into_iter().collect();
        rest.sort();
        out.extend(rest);
        Ok(out)
    }

    /// The registry's label and owners for a lane, when it declares any.
    pub fn lane_meta(&self, lane: &str) -> Option<(String, Vec<String>)> {
        self.workflow
            .lane(lane)
            .map(|l| (l.label.clone(), l.owners.clone()))
    }

    /// The claim TTL this workspace runs with, in minutes.
    pub fn claim_ttl_minutes(&self) -> u32 {
        self.workflow.coordination.claim_ttl_minutes
    }

    /// The lane's inbox (ADR 0015, phase 2): threads on this lane's issues
    /// whose latest comment is not from the lane's own voice — the questions
    /// still waiting for an answer. The lane's voice is its registered
    /// `owners`; a lane without owners falls back to the issue's assignees
    /// plus its current claimant, so an inbox still works before anyone has
    /// curated the registry. Newest activity first.
    pub fn inbox(&self, lane: Option<&str>) -> Result<Vec<InboxItem>, DitError> {
        let mut items = Vec::new();
        for hit in self.all_issues()? {
            let issue = &hit.issue;
            if let Some(want) = lane {
                if issue.lane.as_deref() != Some(want) {
                    continue;
                }
            }
            let comments = self.comments(&issue.id)?;
            for (root, thread) in self.unanswered(issue, &comments) {
                let last = thread.last().unwrap_or(&root);
                items.push(InboxItem {
                    issue: hit.clone(),
                    last_author: last.author.clone(),
                    last_at: last.created.clone(),
                    replies: thread.len().saturating_sub(1),
                    root,
                });
            }
        }
        items.sort_by(|a, b| {
            b.last_at
                .cmp(&a.last_at)
                .then_with(|| b.root.id.cmp(&a.root.id))
        });
        Ok(items)
    }

    /// The issue's threads still waiting for its lane to answer, each as its
    /// first comment and the whole thread. A thread's pulse is its newest
    /// comment, by `created` then id — the order the index lists them in.
    pub(crate) fn unanswered(
        &self,
        issue: &Issue,
        comments: &[Comment],
    ) -> Vec<(Comment, Vec<Comment>)> {
        let voice = self.voice_of(issue);
        let mut open = threads(comments);
        open.retain(|(root, thread)| !voice.contains(&thread.last().unwrap_or(root).author));
        open
    }

    /// Who speaks for this issue's lane: the registered owners, or — before
    /// anyone registered any — the issue's assignees plus its claimant.
    fn voice_of(&self, issue: &dit_model::Issue) -> std::collections::BTreeSet<String> {
        let mut voice: std::collections::BTreeSet<String> = self
            .workflow
            .lane(issue.lane.as_deref().unwrap_or(""))
            .map(|l| l.owners.iter().cloned().collect())
            .unwrap_or_default();
        if voice.is_empty() {
            voice.extend(issue.assignees.iter().cloned());
            if let Some(claimant) = &issue.claimed_by {
                voice.insert(claimant.clone());
            }
        }
        voice
    }
}

/// One unanswered thread: the root comment, who spoke last and when, and how
/// many replies the thread carries.
#[derive(Debug, Clone, PartialEq)]
pub struct InboxItem {
    pub issue: IndexedIssue,
    pub root: Comment,
    pub last_author: String,
    /// RFC3339 — for sorting and display only, never ordering semantics.
    pub last_at: String,
    pub replies: usize,
}

/// Group comments into threads. Returns (root, whole thread including the
/// root, in index order). A reply whose parent is missing from the set
/// becomes its own root — an orphan is still a conversation, not noise to
/// drop.
fn threads(comments: &[Comment]) -> Vec<(Comment, Vec<Comment>)> {
    fn root_of(
        comments: &[Comment],
        c: &Comment,
        by_id: &std::collections::HashMap<IssueId, usize>,
    ) -> IssueId {
        let mut current = c.id;
        let mut guard = 0;
        loop {
            guard += 1;
            if guard > 64 {
                // A reply cycle cannot happen through the write path (a reply
                // must target an existing comment), but a hand-edited file
                // could; break it by treating where we stand as the root.
                return current;
            }
            match by_id.get(&current) {
                Some(&ix) => match comments[ix].reply_to {
                    Some(parent) if by_id.contains_key(&parent) => current = parent,
                    _ => return current,
                },
                None => return current,
            }
        }
    }

    let by_id: std::collections::HashMap<IssueId, usize> = comments
        .iter()
        .enumerate()
        .map(|(ix, c)| (c.id, ix))
        .collect();
    let mut order: Vec<IssueId> = Vec::new();
    let mut grouped: std::collections::HashMap<IssueId, Vec<Comment>> =
        std::collections::HashMap::new();
    for c in comments {
        let root = if c.reply_to.is_some() {
            root_of(comments, c, &by_id)
        } else {
            c.id
        };
        if !grouped.contains_key(&root) {
            order.push(root);
        }
        grouped.entry(root).or_default().push(c.clone());
    }
    order
        .into_iter()
        .filter_map(|root_id| {
            let thread = grouped.remove(&root_id)?;
            let root = comments[*by_id.get(&root_id)?].clone();
            Some((root, thread))
        })
        .collect()
}

/// One ready issue with its derived readiness (ADR 0015).
#[derive(Debug, Clone, PartialEq)]
pub struct ReadyIssue {
    pub issue: IndexedIssue,
    pub readiness: Readiness,
}

/// One issue, the readiness judged for it and what it was judged from, so
/// nobody has to look the blockers up again one issue at a time.
pub(crate) struct Judged {
    pub(crate) issue: IndexedIssue,
    pub(crate) readiness: Readiness,
    /// Each `blocked_by` entry with its status, `None` when it is not in the
    /// index.
    pub(crate) blockers: Vec<(IssueId, Option<String>)>,
}

impl Judged {
    fn into_ready(self) -> ReadyIssue {
        ReadyIssue {
            issue: self.issue,
            readiness: self.readiness,
        }
    }
}

/// What kind of claim operation to run (ADR 0015). The flags are mutually
/// exclusive at the CLI edge; the facade treats `release` first, then
/// `renew`, as the plain claim.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClaimOptions {
    /// Skip the readiness guard and refresh an existing claim's timestamp.
    pub renew: bool,
    /// Take the issue over from another actor's live claim.
    pub takeover: bool,
    /// Clear the claim pair entirely.
    pub release: bool,
    /// The human escape hatch: write the claim regardless of any guard.
    pub force: bool,
}

/// What `claim` did — `wrote: false` means no commit was needed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimReport {
    pub wrote: bool,
    pub note: String,
}

/// Why a claim is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ClaimRefusal {
    /// The issue is finished.
    Terminal { status: String },
    /// A blocker is not through the configured gate, or never will be.
    Blocked {
        unsatisfied: Vec<IssueId>,
        broken: Vec<IssueId>,
    },
    /// Another actor's claim is still live.
    HeldLive { by: String, ttl: u32 },
    /// Another actor's claim expired, and `--renew` is not how to take it.
    StaleRenew { by: String },
}

impl ClaimRefusal {
    /// The refusal as a person reads it, with the way out named.
    fn message(&self) -> String {
        match self {
            ClaimRefusal::Terminal { status } => {
                format!("`{status}` is a terminal status — a finished issue cannot be claimed")
            }
            ClaimRefusal::Blocked {
                unsatisfied,
                broken,
            } => {
                let why: Vec<String> = [
                    ("blockers not through the gate", unsatisfied),
                    ("broken dependencies (cancelled or gone)", broken),
                ]
                .into_iter()
                .filter(|(_, ids)| !ids.is_empty())
                .map(|(what, ids)| {
                    let refs: Vec<String> = ids.iter().map(|b| b.short_ref().to_string()).collect();
                    format!("{what}: {}", refs.join(", "))
                })
                .collect();
                format!(
                    "blocked — {}. Clear the blockers, or pass --force to claim anyway",
                    why.join("; ")
                )
            }
            ClaimRefusal::HeldLive { by, ttl } => format!(
                "claimed live by `{by}` (within the last {ttl} min) — pass --takeover to take it \
                 over"
            ),
            ClaimRefusal::StaleRenew { by } => format!(
                "`{by}`'s claim is stale — claim it plainly (no --renew), or --takeover if you \
                 want the intent recorded as a takeover"
            ),
        }
    }
}

/// One lane for `init_workflow` to register: id (charset-checked like a
/// status id), display label, and the advisory owner aliases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaneSpec {
    pub id: String,
    pub label: String,
    pub owners: Vec<String>,
}

/// What `init_workflow` wrote. A second run reports all-false and writes
/// nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WorkflowInitReport {
    pub schema_created: bool,
    pub lanes_written: bool,
    pub coordination_written: bool,
    pub report_template_written: bool,
}

/// Split `write_workflow` output into (lanes block, coordination block) so
/// `init_workflow` can append exactly those sections to an existing file.
/// Blocks absent from the input come back empty.
fn split_coordination_blocks(text: &str) -> (String, String) {
    let mut lanes = String::new();
    let mut coordination = String::new();
    let mut target: Option<&mut String> = None;
    for line in text.lines() {
        if line.starts_with("lanes:") {
            lanes.push_str("lanes:\n");
            target = Some(&mut lanes);
            continue;
        }
        if line.starts_with("coordination:") {
            coordination.push_str("coordination:\n");
            target = Some(&mut coordination);
            continue;
        }
        if let Some(t) = target.as_deref_mut() {
            if line.starts_with(' ') {
                t.push_str(line);
                t.push('\n');
            } else {
                target = None;
            }
        }
    }
    (lanes, coordination)
}

/// The coordination block `init_workflow` scaffolds when the workspace's
/// settings are still the defaults. The canonical emitter skips a default
/// block (byte-stable round-trips), but scaffolding exists to be read by
/// humans — the knobs should be visible, not implied. Pinned to parse back
/// to `Coordination::default()` by the core tests.
const DEFAULT_COORDINATION_BLOCK: &str = "\
coordination:
  claim_ttl_minutes: 15
  readiness:
    pick_from: todo
    gate: terminal
";

/// The evidence report a waiting actor posts on the blocker's issue (ADR
/// 0015's phase 2): expectation vs actual, with the request and the response
/// verbatim. Seeded by `dit workflow init`, not `dit init` — it belongs to
/// the coordination plane, not to issue authoring.
const TEMPLATE_INTEGRATION_REPORT: &str = include_str!("../templates/integration-report.md");

impl Dit {
    /// Issues this actor may pick up right now (ADR 0015): `pick_from`
    /// status, lane-matching, every blocker through the gate. `until`
    /// overrides the configured gate for this call only ("review-or-later"),
    /// never writing anything back. Readiness is derived — nothing here
    /// touches a file.
    pub fn ready(
        &self,
        lane: Option<&str>,
        until: Option<&str>,
    ) -> Result<Vec<ReadyIssue>, DitError> {
        Ok(self
            .judge_readiness(lane, until)?
            .into_iter()
            .filter(|r| matches!(r.readiness, Readiness::Ready))
            .map(Judged::into_ready)
            .collect())
    }

    /// Issues whose blockers are through the gate but which the workflow
    /// holds back until what they need is proven (ADR 0024) — each with the
    /// scenarios that do not yet hold for its `env`. Empty when the workflow
    /// does not ask for proof. `until` is the gate [`Dit::ready`] was asked
    /// for: judged by another one, an issue could be in neither list.
    pub fn unproven(
        &self,
        lane: Option<&str>,
        until: Option<&str>,
    ) -> Result<Vec<ReadyIssue>, DitError> {
        Ok(self
            .judge_readiness(lane, until)?
            .into_iter()
            .filter(|r| matches!(r.readiness, Readiness::Unproven { .. }))
            .map(Judged::into_ready)
            .collect())
    }

    /// Readiness for every issue in the lane, with proof applied when the
    /// workflow asks for it. Reads the index only (I2): proofs were judged
    /// at reindex, so nothing here reaches the network or the spec's repo.
    pub(crate) fn judge_readiness(
        &self,
        lane: Option<&str>,
        until: Option<&str>,
    ) -> Result<Vec<Judged>, DitError> {
        let gate = match until {
            Some(s) => {
                if !self.workflow.contains_status(s) {
                    return Err(DitError::Refuse(format!(
                        "`{s}` is not one of this workflow's statuses — --until takes a status id"
                    )));
                }
                Some(Gate::Until(s.to_owned()))
            }
            None => None,
        };
        let holding = self.holding_proofs()?;
        let all = self.all_issues()?;
        let by_id: std::collections::HashMap<IssueId, &str> = all
            .iter()
            .map(|h| (h.issue.id, h.issue.status.as_str()))
            .collect();
        let mut out = Vec::new();
        for hit in &all {
            if let Some(want) = lane {
                if hit.issue.lane.as_deref() != Some(want) {
                    continue;
                }
            }
            let blockers: Vec<(IssueId, Option<String>)> = hit
                .issue
                .blocked_by
                .iter()
                .map(|b| (*b, by_id.get(b).map(|s| (*s).to_owned())))
                .collect();
            let r =
                dit_model::readiness(&hit.issue.status, &blockers, &self.workflow, gate.as_ref());
            let r = self.apply_proof(r, &hit.issue, &holding);
            out.push(Judged {
                issue: hit.clone(),
                readiness: r,
                blockers,
            });
        }
        Ok(out)
    }

    /// Readiness of one issue, by the same rules as the whole-lane listing:
    /// the configured gate, then proof.
    pub(crate) fn readiness_of(&self, issue: &Issue) -> Result<Readiness, DitError> {
        let blockers = self.blocker_statuses(issue)?;
        let r = dit_model::readiness(&issue.status, &blockers, &self.workflow, None);
        Ok(self.apply_proof(r, issue, &self.holding_proofs()?))
    }

    /// The status of each issue this one waits on, looked up one by one;
    /// `None` for one that is not in the index.
    fn blocker_statuses(&self, issue: &Issue) -> Result<Vec<(IssueId, Option<String>)>, DitError> {
        issue
            .blocked_by
            .iter()
            .map(|b| {
                let found = self.index.get_issue(b)?;
                Ok((*b, found.map(|t| t.issue.status)))
            })
            .collect()
    }

    /// The (scenario, environment) pairs with a proof that still holds; empty
    /// when the workflow does not ask for proof.
    fn holding_proofs(&self) -> Result<HashSet<(String, String)>, DitError> {
        if self.workflow.coordination.readiness.proof == dit_model::ProofMode::Off {
            return Ok(HashSet::new());
        }
        Ok(self
            .index
            .morse_proofs()?
            .into_iter()
            .filter(|p| p.broken.is_none() && p.stale_by == Some(0))
            .map(|p| (p.scenario, p.env))
            .collect())
    }

    fn apply_proof(
        &self,
        readiness: Readiness,
        issue: &Issue,
        holding: &HashSet<(String, String)>,
    ) -> Readiness {
        dit_model::apply_proof(
            readiness,
            &issue.needs_scenarios,
            issue.env.as_deref(),
            self.workflow.coordination.readiness.proof,
            |scenario, env| holding.contains(&(scenario.to_owned(), env.to_owned())),
        )
    }

    /// Claim an issue as an actor's exclusive intent, renew a claim, take one
    /// over, or release it (ADR 0015) — one commit when it writes. The CLI
    /// guards live here, not in docs: claiming a terminal issue, an issue
    /// with unsatisfied or broken blockers, or an issue another actor holds
    /// live is refused with the way out named. A claim is advisory, never a
    /// lock: staleness only unlocks takeover.
    pub fn claim(
        &mut self,
        id: &IssueId,
        actor: &str,
        opts: ClaimOptions,
    ) -> Result<ClaimReport, DitError> {
        let target = self
            .index
            .get_issue(id)?
            .ok_or_else(|| DitError::NotFound(id.as_str().to_owned()))?;
        let issue = &target.issue;
        let ttl = self.workflow.coordination.claim_ttl_minutes;
        let now = OffsetDateTime::now_utc();
        let liveness = claim_liveness(
            issue.claimed_by.as_deref(),
            issue.claimed_at.as_deref(),
            now,
            ttl,
        );
        let holder = issue.claimed_by.clone();

        if opts.release {
            if let (Some(holder), ClaimLiveness::Live) = (&holder, liveness) {
                if holder != actor && !opts.force {
                    return Err(DitError::Refuse(format!(
                        "{} is claimed live by `{holder}` — only they may release it, or pass \
                         --force",
                        id.short_ref().as_str()
                    )));
                }
            }
            let mut tx = self.transaction(actor)?;
            tx.set_fields(
                id,
                FieldPatch {
                    clear: vec![ClearableField::ClaimedBy, ClearableField::ClaimedAt],
                    ..FieldPatch::default()
                },
            )?;
            tx.commit(&format!("release {}: {}", id.short_ref().as_str(), actor))?;
            return Ok(ClaimReport {
                wrote: true,
                note: "released".into(),
            });
        }

        let blockers = self.blocker_statuses(issue)?;
        if let Some(refusal) = self.claim_refusal(issue, &blockers, actor, opts, now) {
            return Err(DitError::Refuse(refusal.message()));
        }
        if holder.as_deref() == Some(actor)
            && liveness == ClaimLiveness::Live
            && !opts.renew
            && !opts.force
        {
            return Ok(ClaimReport {
                wrote: false,
                note: format!(
                    "already claimed by you (live, TTL {ttl} min) — --renew refreshes it"
                ),
            });
        }

        let mut tx = self.transaction(actor)?;
        tx.set_fields(
            id,
            FieldPatch {
                claimed_by: Some(actor.to_owned()),
                claimed_at: Some(dit_model::format_rfc3339(now)),
                ..FieldPatch::default()
            },
        )?;
        tx.commit(&format!("claim {} as {}", id.short_ref().as_str(), actor))?;
        Ok(ClaimReport {
            wrote: true,
            note: format!("claimed as {actor}"),
        })
    }

    /// Why claiming `issue` would be refused, or `None` when it would not —
    /// the one guard behind [`Dit::claim`] and every answer to "can I pick
    /// this up", so the two cannot disagree. `blockers` pairs each
    /// `blocked_by` entry with its status, `None` when it is not in the index.
    /// Releasing a claim has its own rule.
    pub(crate) fn claim_refusal(
        &self,
        issue: &Issue,
        blockers: &[(IssueId, Option<String>)],
        actor: &str,
        opts: ClaimOptions,
        now: OffsetDateTime,
    ) -> Option<ClaimRefusal> {
        // No claiming work that cannot be picked up. `--renew` refreshes an
        // existing claim and skips this (the issue may legitimately have
        // moved on since).
        if !opts.renew {
            if self.workflow.is_terminal(&issue.status) {
                return Some(ClaimRefusal::Terminal {
                    status: issue.status.clone(),
                });
            }
            let judged = dit_model::readiness(&issue.status, blockers, &self.workflow, None);
            if let Readiness::Blocked {
                unsatisfied,
                broken,
            } = judged
            {
                if !opts.force {
                    return Some(ClaimRefusal::Blocked {
                        unsatisfied,
                        broken,
                    });
                }
            }
        }

        // Exclusivity: only another actor's claim stands in the way.
        let holder = issue.claimed_by.as_deref().filter(|by| *by != actor)?;
        if opts.takeover || opts.force {
            return None;
        }
        let ttl = self.workflow.coordination.claim_ttl_minutes;
        match claim_liveness(Some(holder), issue.claimed_at.as_deref(), now, ttl) {
            ClaimLiveness::Live => Some(ClaimRefusal::HeldLive {
                by: holder.to_owned(),
                ttl,
            }),
            // A stale claim is takable by plain `claim`; reaching for
            // `--renew` on someone else's claim reads like a mistake, so
            // name the right move.
            ClaimLiveness::Stale if opts.renew => Some(ClaimRefusal::StaleRenew {
                by: holder.to_owned(),
            }),
            ClaimLiveness::Stale | ClaimLiveness::None => None,
        }
    }

    /// Scaffold the coordination plane in this workspace (ADR 0015): the
    /// lane registry + coordination block in workflow.yaml, and the peer
    /// protocol section in CLAUDE.md. Idempotent — a second run writes
    /// nothing. Existing workflow.yaml hand edits and comments survive: the
    /// new blocks are appended textually, only when their top-level keys are
    /// absent.
    pub fn init_workflow(&mut self, lanes: &[LaneSpec]) -> Result<WorkflowInitReport, DitError> {
        let _lock = self.lock_for_writing("dit workflow init")?;
        let mut report = WorkflowInitReport::default();

        // 1. workflow.yaml — create with the canonical default when absent,
        //    append the blocks when present but without them.
        let schema_path = self.store.layout().workflow_yaml();
        let aux = Workflow {
            lanes: lanes
                .iter()
                .map(|l| dit_model::Lane {
                    id: l.id.clone(),
                    label: l.label.clone(),
                    owners: l.owners.clone(),
                })
                .collect(),
            coordination: self.workflow.coordination.clone(),
            ..Workflow::default_workflow()
        };
        let aux_text = dit_parse::write_workflow(&aux);
        let (lanes_block, coordination_block) = split_coordination_blocks(&aux_text);
        // The emitter skips a default coordination block; the scaffold
        // writes it anyway, so the knobs are visible from day one.
        let coordination_block = if coordination_block.is_empty() {
            DEFAULT_COORDINATION_BLOCK.to_owned()
        } else {
            coordination_block
        };
        let text = match std::fs::read_to_string(&schema_path) {
            Ok(text) => {
                let has_lanes = text.lines().any(|l| l.starts_with("lanes:"));
                let has_coordination = text.lines().any(|l| l.starts_with("coordination:"));
                if has_lanes && has_coordination {
                    text
                } else {
                    let mut text = text;
                    if !text.ends_with('\n') {
                        text.push('\n');
                    }
                    if !has_lanes {
                        text.push_str(&lanes_block);
                        report.lanes_written = true;
                    }
                    if !has_coordination {
                        text.push_str(&coordination_block);
                        report.coordination_written = true;
                    }
                    text
                }
            }
            Err(_) => {
                report.schema_created = true;
                report.lanes_written = true;
                report.coordination_written = true;
                // Seed the whole canonical file: the workspace gets a
                // materialized workflow, not just the new blocks.
                let mut seeded = dit_parse::write_workflow(&Workflow::default_workflow());
                if !seeded.ends_with('\n') {
                    seeded.push('\n');
                }
                seeded.push_str(&lanes_block);
                seeded.push_str(&coordination_block);
                seeded
            }
        };
        if report.lanes_written || report.coordination_written || report.schema_created {
            let parent = schema_path.parent().ok_or_else(|| {
                DitError::Refuse("workflow.yaml must live inside a directory".into())
            })?;
            std::fs::create_dir_all(parent)?;
            atomic::write(&schema_path, &text)?;
        }

        // Agent-facing rules are no longer written here: they live in one
        // generated document and are installed by `dit ai` (ADR 0021).

        // 3. The evidence-report template, seeded like every other template:
        // only when absent, hand edits survive.
        let report_template = self
            .store
            .layout()
            .templates_dir()
            .join("integration-report.md");
        if !report_template.exists() {
            std::fs::create_dir_all(report_template.parent().ok_or_else(|| {
                DitError::Refuse("templates dir must live inside a directory".into())
            })?)?;
            atomic::write(&report_template, TEMPLATE_INTEGRATION_REPORT)?;
            report.report_template_written = true;
        }

        self.reload_schema();

        let root = self.repo.root().to_owned();
        if report.lanes_written || report.coordination_written || report.schema_created {
            let rel = rel_to_root(&root, &schema_path);
            self.repo.add(&rel)?;
        }
        if report.report_template_written {
            let rel = rel_to_root(&root, &report_template);
            self.repo.add(&rel)?;
        }
        if report.lanes_written
            || report.coordination_written
            || report.schema_created
            || report.report_template_written
        {
            self.repo
                .commit("init workflow coordination: lanes and claim settings")?;
        }
        Ok(report)
    }

    /// Fetch + rebase + push through the merge driver, then rebuild the
    /// index if anything arrived. Conflicts are a field on the report, not
    /// an error — the caller has to show them to somebody.
    ///
    /// The rebase and the rebuild run under the write lock (ADR 0036); fetch
    /// and push do not, so a slow network never holds up a writer.
    pub fn sync(&mut self, opts: SyncOptions) -> Result<SyncReport, DitError> {
        let mut opts = opts;
        let lock_path = self.store.layout().write_lock();
        let take_lock = || {
            acquire_lock_waiting(&lock_path, SYNC_HOLDER, |_| true).map_err(|e| match e {
                DitError::Busy { held_by } => VcsError::Busy(held_by),
                other => VcsError::Busy(other.to_string()),
            })
        };
        let report =
            dit_vcs::sync_guarded(&self.repo, &mut opts, take_lock).map_err(|e| match e {
                VcsError::Busy(held_by) => DitError::Busy { held_by },
                other => DitError::Vcs(other),
            })?;
        // A pull moved HEAD (or a rebase rewrote it), and a conflicted
        // rebase leaves the repo mid-flight — both mean the index no longer
        // describes reality. Rebuild only when the tree is usable; during a
        // conflict stop, the index stays at the last good point. A held sync
        // undid the stop, but a clean rebase before it may have moved HEAD.
        let usable = report.needs_human.is_empty() || report.held.is_some();
        if report.pulled > 0 && usable {
            let _lock = acquire_lock_waiting(&lock_path, SYNC_HOLDER, |_| true)?;
            self.reindex(ReindexMode::All)?;
        }
        Ok(report)
    }
}
