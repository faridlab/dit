//! What an actor can pick up, for programs: [`Dit::ready_list`] is `dit ready`
//! as one versioned answer (ADR 0039). It says for each issue whether a plain
//! `dit claim` by that actor would go through, and names what it could not
//! read. It is advice from one moment: the claim decides.

use dit_model::{Gate, IssueId, Priority, ProofMode, Readiness, StatusCategory};
use serde_json::{json, Value};
use time::OffsetDateTime;

use crate::coordination::{ClaimRefusal, Judged};
use crate::page::{clip, section_items_json, unproven_names, NAME_CHARS, TITLE_CHARS};
use crate::{ClaimOptions, ClaimView, Dit, DitError, FollowUp, IndexSnapshot, Locator, Section};

/// The name and version of the JSON form. A reader ignores keys it does not
/// know; the version rises only when one is removed or changes meaning.
pub const READY_SCHEMA: &str = "dit.ready";
pub const READY_VERSION: u32 = 1;

/// How many issues one list holds: a page a reader can take in, and the most
/// it may ask for.
pub const DEFAULT_READY_LIMIT: usize = 50;
pub const MAX_READY_LIMIT: usize = 500;

/// Which issues to list, by which gate, and for whom.
#[derive(Debug, Clone)]
pub struct ReadyRequest {
    pub lane: Option<String>,
    /// A status id to use as the gate instead of the configured one.
    pub until: Option<String>,
    /// Who would claim.
    pub actor: String,
    /// The name delivery serves this workspace under (`-W <name>`).
    pub workspace: Option<String>,
    /// The most issues in each list, 1 to [`MAX_READY_LIMIT`].
    pub limit: usize,
    /// The reader's clock, for whether a claim is still live.
    pub now: OffsetDateTime,
}

impl ReadyRequest {
    /// Every lane at the configured gate, now, with no workspace name.
    pub fn new(actor: &str) -> ReadyRequest {
        ReadyRequest {
            lane: None,
            until: None,
            actor: actor.to_owned(),
            workspace: None,
            limit: DEFAULT_READY_LIMIT,
            now: OffsetDateTime::now_utc(),
        }
    }
}

/// The issues that can be started, and those only a proof holds back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadyList {
    pub workspace: Option<String>,
    pub index: IndexSnapshot,
    pub actor: String,
    pub lane: Option<String>,
    /// The gate both lists were judged by.
    pub gate: Gate,
    pub configured_gate: Gate,
    /// The caller named the gate.
    pub gate_overridden: bool,
    pub pick_from: StatusCategory,
    pub proof: ProofMode,
    pub claim_ttl_minutes: u32,
    /// Issue files that do not parse, in the whole workspace: which lane they
    /// are in, or whether they are ready, nobody can tell.
    pub unreadable_issues: usize,
    pub ready: Section<ReadyItem>,
    /// Blockers through the gate, a needed scenario not proven.
    pub held: Section<ReadyItem>,
}

/// One issue of a [`ReadyList`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadyItem {
    pub id: IssueId,
    pub number: Option<u32>,
    pub title: String,
    pub title_truncated: bool,
    pub status: String,
    pub priority: Option<Priority>,
    pub lane: Option<String>,
    pub env: Option<String>,
    /// The scenarios it needs that are not proven in `env`; empty when ready.
    pub unproven_scenarios: Vec<String>,
    pub unproven_omitted: usize,
    pub claim: Option<ClaimView>,
    /// Why the actor should not pick it; `None` when a plain claim goes
    /// through.
    pub not_pickable: Option<NotPickable>,
    /// Claims it for the actor; only when it is pickable.
    pub claim_command: Option<FollowUp>,
}

/// Why a listed issue is not for the caller to pick, the first that applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotPickable {
    /// It waits for a proof. `dit claim` does not check this.
    Unproven,
    /// The workflow counts its status as finished.
    TerminalStatus,
    /// It is ready only by the gate the caller named; a claim uses the
    /// configured one.
    BlockedAtConfiguredGate,
    /// Another actor holds it.
    ClaimedByOther,
}

impl NotPickable {
    /// The spelling every output uses.
    pub fn as_str(self) -> &'static str {
        match self {
            NotPickable::Unproven => "unproven",
            NotPickable::TerminalStatus => "terminal_status",
            NotPickable::BlockedAtConfiguredGate => "blocked_at_configured_gate",
            NotPickable::ClaimedByOther => "claimed_by_other",
        }
    }
}

impl From<ClaimRefusal> for NotPickable {
    fn from(refusal: ClaimRefusal) -> NotPickable {
        match refusal {
            ClaimRefusal::Terminal { .. } => NotPickable::TerminalStatus,
            ClaimRefusal::Blocked { .. } => NotPickable::BlockedAtConfiguredGate,
            ClaimRefusal::HeldLive { .. } | ClaimRefusal::StaleRenew { .. } => {
                NotPickable::ClaimedByOther
            }
        }
    }
}

impl Dit {
    /// What `request.actor` can pick up, from the index as it stands. Nothing
    /// here is stored (I5): it is derived again on every read.
    pub fn ready_list(&self, request: &ReadyRequest) -> Result<ReadyList, DitError> {
        if !(1..=MAX_READY_LIMIT).contains(&request.limit) {
            return Err(DitError::Refuse(format!(
                "the limit is 1 to {MAX_READY_LIMIT} issues"
            )));
        }
        let ((judged, unreadable_issues), index) = self.observed(|_| {
            Ok((
                self.judge_readiness(request.lane.as_deref(), request.until.as_deref())?,
                self.unreadable_issues()?,
            ))
        })?;
        let mut ready = Vec::new();
        let mut held = Vec::new();
        for issue in &judged {
            match &issue.readiness {
                Readiness::Ready => ready.push(self.ready_item(issue, request)),
                Readiness::Unproven { .. } => held.push(self.ready_item(issue, request)),
                Readiness::NotPickable | Readiness::Blocked { .. } => {}
            }
        }
        let rules = &self.workflow.coordination.readiness;
        Ok(ReadyList {
            workspace: request.workspace.clone(),
            index,
            actor: request.actor.clone(),
            lane: request.lane.clone(),
            gate: match &request.until {
                Some(status) => Gate::Until(status.clone()),
                None => rules.gate.clone(),
            },
            configured_gate: rules.gate.clone(),
            gate_overridden: request.until.is_some(),
            pick_from: rules.pick_from,
            proof: rules.proof,
            claim_ttl_minutes: self.claim_ttl_minutes(),
            unreadable_issues,
            ready: ready_section(ready, request, unreadable_issues),
            held: ready_section(held, request, unreadable_issues),
        })
    }

    /// [`Dit::ready_list`] from an index that matches HEAD, or
    /// [`DitError::NotCurrent`]: work another session finished or claimed is
    /// not offered from an older state.
    pub fn ready_list_current(&mut self, request: &ReadyRequest) -> Result<ReadyList, DitError> {
        self.settled(|dit| dit.ready_list(request), |list| &list.index)
    }

    /// How many issue files at HEAD do not parse. The index holds nothing of
    /// them (I2), so every list of issues is missing them.
    pub fn unreadable_issues(&self) -> Result<usize, DitError> {
        Ok(self.broken_files()?.issues())
    }

    fn ready_item(&self, judged: &Judged, request: &ReadyRequest) -> ReadyItem {
        let issue = &judged.issue.issue;
        let (title, title_truncated) = clip(&issue.title, TITLE_CHARS);
        let name = |text: &String| clip(text, NAME_CHARS).0;
        let (unproven_scenarios, unproven_omitted) = unproven_names(&judged.readiness);
        let not_pickable = match judged.readiness {
            Readiness::Unproven { .. } => Some(NotPickable::Unproven),
            _ => self
                .claim_refusal(
                    issue,
                    &judged.blockers,
                    &request.actor,
                    ClaimOptions::default(),
                    request.now,
                )
                .map(NotPickable::from),
        };
        // `--me` because this was judged for one actor, and the shell that
        // runs the command may answer to another.
        let me = format!("--me={}", request.actor);
        let claim = [me.as_str(), "claim", issue.id.as_str()];
        ReadyItem {
            id: issue.id,
            number: issue.number,
            title,
            title_truncated,
            status: name(&issue.status),
            priority: issue.priority,
            lane: issue.lane.as_ref().map(name),
            env: issue.env.as_ref().map(name),
            unproven_scenarios,
            unproven_omitted,
            claim: ClaimView::of(issue, request.now, self.claim_ttl_minutes()),
            claim_command: not_pickable
                .is_none()
                .then(|| FollowUp::dit(request.workspace.as_deref(), &claim)),
            not_pickable,
        }
    }
}

/// The first issues of one list, most urgent first, and what reads the rest.
fn ready_section(
    mut items: Vec<ReadyItem>,
    request: &ReadyRequest,
    unreadable_issues: usize,
) -> Section<ReadyItem> {
    items.sort_by_key(|i| {
        let by_priority = (i.priority.is_none(), i.priority);
        (by_priority, i.number.is_none(), i.number, i.id)
    });
    let total = items.len();
    items.truncate(request.limit);
    let omitted = total - items.len();

    let workspace = request.workspace.as_deref();
    let mut more = Vec::new();
    if omitted > 0 {
        // The same question again: for the same actor, lane and gate.
        let me = format!("--me={}", request.actor);
        let lane = request.lane.as_ref().map(|lane| format!("--lane={lane}"));
        let until = request.until.as_ref().map(|gate| format!("--until={gate}"));
        let mut ask = vec![me.as_str(), "ready"];
        ask.extend(lane.as_deref());
        ask.extend(until.as_deref());
        if request.limit < MAX_READY_LIMIT {
            let limit = format!("--limit={}", total.min(MAX_READY_LIMIT));
            let raised = [ask.as_slice(), &[&limit, "--format=json"]].concat();
            more.push(FollowUp::dit(workspace, &raised));
        }
        if total > MAX_READY_LIMIT {
            // Past the highest limit: the lanes to narrow by, or, inside one,
            // the text form, which is never cut.
            more.push(match request.lane {
                None => FollowUp::dit(workspace, &["workflow", "lanes"]),
                Some(_) => FollowUp::dit(workspace, &ask),
            });
        }
    }
    if unreadable_issues > 0 {
        // `reindex` names each file it skips, and why.
        more.push(FollowUp::dit(workspace, &["reindex"]));
    }
    Section {
        reason: None,
        total: Some(total),
        items,
        incomplete: unreadable_issues > 0,
        omitted_budget: 0,
        omitted_limit: omitted,
        more,
    }
}

impl ReadyList {
    /// The versioned form for programs. Every key is always present; one
    /// with nothing to say is `null`.
    pub fn to_json(&self) -> Value {
        let section = |list: &Section<ReadyItem>, readiness: &str| {
            section_items_json(list, |item| item.json(readiness))
        };
        json!({
            "schema": READY_SCHEMA,
            "version": READY_VERSION,
            "workspace": { "name": self.workspace },
            "index": self.index.json(),
            "actor": self.actor,
            "lane": self.lane,
            "gate": {
                "effective": self.gate.as_str(),
                "configured": self.configured_gate.as_str(),
                "overridden": self.gate_overridden,
            },
            "pick_from": self.pick_from.as_str(),
            "proof": self.proof.as_str(),
            "claim_ttl_minutes": self.claim_ttl_minutes,
            "unreadable_issues": self.unreadable_issues,
            "ready": section(&self.ready, "ready"),
            "held": section(&self.held, "unproven"),
        })
    }
}

impl ReadyItem {
    /// Whether a plain `dit claim` by the actor goes through.
    pub fn pickable(&self) -> bool {
        self.not_pickable.is_none()
    }

    fn json(&self, readiness: &str) -> Value {
        json!({
            "locator": Locator::Issue { id: self.id }.json(),
            "short_ref": self.id.short_ref().as_str(),
            "number": self.number,
            "title": self.title,
            "title_truncated": self.title_truncated,
            "status": self.status,
            "priority": self.priority.map(Priority::as_str),
            "lane": self.lane,
            "readiness": readiness,
            "unproven_scenarios": self.unproven_scenarios,
            "unproven_omitted": self.unproven_omitted,
            "env": self.env,
            "claim": self.claim.as_ref().map(ClaimView::json),
            "pickable": self.pickable(),
            "not_pickable_reason": self.not_pickable.map(NotPickable::as_str),
            "claim_command": self.claim_command.as_ref().map(FollowUp::json),
        })
    }
}
