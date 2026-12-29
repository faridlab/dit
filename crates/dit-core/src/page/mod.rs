//! The context page: the one read a task starts with. [`Dit::issue_context`]
//! assembles it once — the issue, what it waits on, the decisions that apply,
//! its body, the code to read — and [`IssueContext`] renders it as text for
//! people or as versioned JSON for programs, so the two cannot disagree.
//!
//! Every pointer is a typed locator that says whether its target can be
//! reached, every section says what it left out, and the whole says which
//! commit it describes. A budgeted answer that drops something silently looks
//! complete, and a reader then acts on what it did not see.

use std::collections::{BTreeMap, BTreeSet};

use dit_model::{
    claim_liveness, format_rfc3339, parse_rfc3339, BlockerState, ClaimLiveness, Comment,
    DataLayout, Gate, Issue, IssueId, IssueKind, Priority, ProofMode, Readiness, StatusCategory,
};
use serde_json::Value;
use time::OffsetDateTime;

use crate::{Dit, DitError, FollowUp, IndexSnapshot, IssueBrief, IssueRelations};

mod brief;
mod code;
mod decisions;
mod render;

pub use brief::{AiContextSection, AiContextStart, DocPointer};
use code::CodeSection;
pub(crate) use code::{code_pointer, root_states};
pub use code::{CodeRootState, CodeRootView};
use decisions::Pages;
pub use render::{one_line, CONTEXT_SCHEMA, CONTEXT_VERSION};
pub(crate) use render::{section_items_json, unproven_names};

/// The budgets an answer accepts, in tokens (see [`token_cost`]).
pub const MIN_BUDGET: usize = 0;
pub const DEFAULT_BUDGET: usize = 3_000;
pub const MAX_BUDGET: usize = 20_000;
/// No rendered answer is longer than this, whatever the workspace holds.
pub const MAX_CONTEXT_BYTES: usize = 262_144;

/// Authored text the answer always carries is cut, so no workspace can make
/// it unbounded: sentences to the first, names to the second.
pub(crate) const TITLE_CHARS: usize = 240;
pub(crate) const NAME_CHARS: usize = 80;
const EXCERPT_CHARS: usize = 160;
/// The most names in one always-present list.
const MAX_NAMES: usize = 16;

const MAX_BLOCKERS: usize = 50;
const MAX_DECISIONS: usize = 20;
const MAX_QUESTIONS: usize = 5;
const MAX_COMMENTS: usize = 5;
const MAX_RELATED: usize = 30;

/// What to read, how much of it, and for whom.
#[derive(Debug, Clone)]
pub struct ContextRequest {
    pub reference: String,
    pub budget: usize,
    /// The name delivery serves this workspace under (`-W <name>`,
    /// `/w/<name>/`).
    pub workspace: Option<String>,
    /// The public origin of a server, e.g. `https://dit.example.com`.
    pub base_url: Option<String>,
    /// The reader's clock, for whether a claim is still live.
    pub now: OffsetDateTime,
}

impl ContextRequest {
    /// A request at the current time, with no workspace name and no origin.
    pub fn new(reference: &str, budget: usize) -> ContextRequest {
        ContextRequest {
            reference: reference.to_owned(),
            budget,
            workspace: None,
            base_url: None,
            now: OffsetDateTime::now_utc(),
        }
    }
}

/// Where something is, in the one shape its kind has.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Locator {
    Issue {
        id: IssueId,
    },
    Doc {
        path: String,
    },
    /// A comment, and the issue it belongs to.
    Comment {
        id: IssueId,
        issue: IssueId,
    },
    Code {
        root: String,
        path: String,
        symbol: Option<String>,
        line: Option<u32>,
    },
}

/// Why a locator's target cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unreachable {
    /// Nothing is there: deleted, or never existed.
    Missing,
    /// It is there, and cannot be parsed.
    Unreadable,
    /// Its code root is not registered in this workspace.
    NotRegistered,
    /// Its code root is not in the code map on this machine.
    NotIndexed,
    /// Its code root is a linked checkout, which a team server does not read.
    Confined,
}

/// A locator and whether following it works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pointer {
    pub locator: Locator,
    /// `None` when the target can be reached.
    pub unreachable: Option<Unreachable>,
}

impl Pointer {
    fn to(locator: Locator) -> Pointer {
        Pointer {
            locator,
            unreachable: None,
        }
    }
}

/// How much of a section an answer holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    /// All of it — nothing at all, when the total is 0.
    Complete,
    Partial,
    /// There is something, and none of it is shown.
    Omitted,
    /// It could not be computed, which is not the same as empty.
    Unavailable,
}

/// The first items of one ranked list, and what was left out of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section<T> {
    /// Why the section could not be computed; set only then.
    pub reason: Option<&'static str>,
    /// `None` only when the section could not be computed.
    pub total: Option<usize>,
    pub items: Vec<T>,
    /// Part of what it is made from could not be read, so something may be
    /// missing that no count here covers.
    pub incomplete: bool,
    pub omitted_budget: usize,
    pub omitted_limit: usize,
    /// The commands that read the rest.
    pub more: Vec<FollowUp>,
}

impl<T> Section<T> {
    /// A section nothing can be said about, which is not an empty one.
    fn unavailable(reason: &'static str, more: Vec<FollowUp>) -> Section<T> {
        Section {
            reason: Some(reason),
            total: None,
            items: Vec::new(),
            incomplete: false,
            omitted_budget: 0,
            omitted_limit: 0,
            more,
        }
    }

    /// Whether the section is whole, cut, or could not be computed.
    pub fn availability(&self) -> Availability {
        match availability(self.total, self.items.len()) {
            Availability::Complete if self.incomplete => Availability::Partial,
            other => other,
        }
    }
}

fn availability(total: Option<usize>, shown: usize) -> Availability {
    match total {
        None => Availability::Unavailable,
        Some(total) if total == shown => Availability::Complete,
        Some(_) if shown == 0 => Availability::Omitted,
        Some(_) => Availability::Partial,
    }
}

/// Everything one answer says about an issue.
#[derive(Debug, Clone, PartialEq)]
pub struct IssueContext {
    pub workspace: Option<String>,
    pub index: IndexSnapshot,
    pub issue: ContextIssue,
    pub readiness: ContextReadiness,
    pub budget: BudgetReport,
    pub ai_context: AiContextSection,
    pub blockers: Section<BlockerItem>,
    pub decisions: Section<DecisionItem>,
    pub conflicts: Vec<DecisionConflict>,
    pub conflicts_omitted: usize,
    /// Linked pages past the read limit: a decision among them is not listed
    /// as one.
    pub pages_not_read: usize,
    /// Pages asked for that do not parse; one of them may be a decision.
    pub pages_unreadable: usize,
    pub questions: Section<QuestionItem>,
    pub comments: Section<CommentItem>,
    /// Comment files of this issue that do not parse, so neither the comments
    /// nor the open questions hold them.
    pub comments_unreadable: usize,
    pub body: BodySection,
    pub related: Section<RelatedItem>,
    /// Links the issue makes that name neither an issue nor a page's path.
    pub unresolved_links: usize,
    pub code: Section<CodeItem>,
    pub code_roots: Vec<CodeRootView>,
    pub code_roots_omitted: usize,
    /// `dit-map` fences in linked pages that do not parse.
    pub code_maps_unreadable: usize,
}

/// Who the issue is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextIssue {
    pub id: IssueId,
    pub number: Option<u32>,
    pub title: String,
    pub title_truncated: bool,
    pub kind: IssueKind,
    pub status: String,
    pub priority: Option<Priority>,
    pub lane: Option<String>,
    pub assignees: Vec<String>,
    pub assignees_omitted: usize,
    pub claim: Option<ClaimView>,
    /// The browser route that opens it, by its permanent id.
    pub permalink_path: String,
    pub permalink_url: Option<String>,
}

/// Whether the issue can be picked up, and by which rules that was judged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextReadiness {
    pub state: Readiness,
    pub gate: Gate,
    pub pick_from: StatusCategory,
    pub proof: ProofMode,
    pub env: Option<String>,
}

/// Who holds an issue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimView {
    pub by: String,
    pub at: Option<String>,
    pub expires_at: Option<String>,
    pub state: ClaimState,
}

/// Whether a claim is worth respecting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimState {
    Live,
    Stale,
    /// Its timestamp is missing or unreadable, so it holds nothing.
    Malformed,
}

impl ClaimView {
    pub(crate) fn of(issue: &Issue, now: OffsetDateTime, ttl_minutes: u32) -> Option<ClaimView> {
        let by = issue.claimed_by.as_deref()?;
        let at = issue.claimed_at.as_deref();
        let expires_at = at
            .and_then(|at| parse_rfc3339(at).ok())
            .and_then(|at| at.checked_add(time::Duration::minutes(i64::from(ttl_minutes))));
        Some(ClaimView {
            by: clip(by, NAME_CHARS).0,
            at: at.map(|at| clip(at, NAME_CHARS).0),
            expires_at: expires_at.map(format_rfc3339),
            state: match claim_liveness(Some(by), at, now, ttl_minutes) {
                ClaimLiveness::Live => ClaimState::Live,
                ClaimLiveness::Stale => ClaimState::Stale,
                ClaimLiveness::None => ClaimState::Malformed,
            },
        })
    }
}

/// What the budget bought, and the budget worth asking for next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetReport {
    pub requested: usize,
    pub used: usize,
    /// `None` when the budget cut nothing, or cannot be raised.
    pub next: Option<usize>,
    pub retry: Option<FollowUp>,
}

/// One entry of the issue's `blocked_by`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockerItem {
    pub id: IssueId,
    pub state: BlockerState,
    /// `None` when the blocker is not in the index.
    pub found: Option<BlockerFacts>,
    /// It is not in the index because its file does not parse.
    pub unreadable: bool,
}

/// What the index knows of a blocker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockerFacts {
    pub number: Option<u32>,
    pub title: String,
    pub status: String,
    pub lane: Option<String>,
    pub claim: Option<ClaimView>,
}

/// A decision page around the issue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionItem {
    pub path: String,
    pub title: String,
    /// The status its author wrote, which takes no part in `state`.
    pub authored_status: Option<String>,
    pub linked: Vec<LinkedBy>,
    /// The page names this issue under `## Applies to`.
    pub applies_to: bool,
    pub state: DecisionState,
    pub supersedes: Vec<String>,
    pub superseded_by: Vec<String>,
    /// Pages linking to it that were not read or do not parse. Any of them
    /// may supersede it.
    pub unread_links: Vec<String>,
    pub unread_links_omitted: usize,
}

/// How a decision page came to be listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LinkedBy {
    FromIssue,
    FromPage,
    /// Only because it supersedes one that is linked.
    Successor,
}

/// Whether a decision stands, by what the decision pages say of each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DecisionState {
    /// The records contradict each other here; a person has to decide.
    Conflict,
    /// Nothing read replaces it, and a page linking to it could not be read.
    Unknown,
    Active,
    Superseded,
}

/// Decisions whose records do not settle which one governs.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct DecisionConflict {
    pub kind: ConflictKind,
    pub paths: Vec<String>,
    pub paths_omitted: usize,
    /// The page two records both supersede.
    pub over: Option<String>,
}

/// What makes a [`DecisionConflict`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ConflictKind {
    CompetingSuccessors,
    Cycle,
}

/// A thread on the issue still waiting for its lane to answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionItem {
    pub issue: IssueId,
    /// The thread's first comment.
    pub root: IssueId,
    pub author: String,
    pub last_author: String,
    pub last_at: String,
    pub replies: usize,
}

/// One comment on the issue: who, when, how it begins, and the whole of it
/// when the budget has room. A comment is discussion — what was decided is in the decisions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentItem {
    pub issue: IssueId,
    pub id: IssueId,
    pub author: String,
    pub at: String,
    pub reply_to: Option<IssueId>,
    /// Its first line that says anything; `None` when the budget had no room
    /// for it.
    pub excerpt: Option<String>,
    pub excerpt_truncated: bool,
    /// The whole comment as written, when the excerpt is cut and the budget
    /// had room for all of it.
    pub text: Option<String>,
}

/// How a related thing relates to the issue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Relation {
    Epic,
    Child,
    Blocks,
    FedBy,
    Feeds,
    LinksTo,
    LinkedFrom,
}

/// Something the issue relates to, other than its blockers and decisions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelatedItem {
    pub relation: Relation,
    pub pointer: Pointer,
    pub number: Option<u32>,
    pub title: Option<String>,
    pub status: Option<String>,
    /// A page's own `kind:`; `None` also when the page was not read.
    pub doc_kind: Option<String>,
}

impl RelatedItem {
    fn issue(relation: Relation, issue: &IssueBrief, broken: &BrokenFiles) -> RelatedItem {
        RelatedItem {
            relation,
            pointer: Pointer {
                locator: Locator::Issue { id: issue.id },
                unreachable: issue.gone.then(|| match broken.holds_issue(&issue.id) {
                    true => Unreachable::Unreadable,
                    false => Unreachable::Missing,
                }),
            },
            number: issue.number,
            title: (!issue.gone).then(|| clip(&issue.title, TITLE_CHARS).0),
            status: (!issue.gone).then(|| clip(&issue.status, NAME_CHARS).0),
            doc_kind: None,
        }
    }

    fn page(relation: Relation, path: String, pages: &Pages<'_>) -> RelatedItem {
        let (unreachable, head) = pages.look(&path);
        RelatedItem {
            relation,
            number: None,
            title: head.and_then(|h| h.title.clone()),
            status: None,
            doc_kind: head.and_then(|h| h.kind.clone()),
            pointer: Pointer {
                locator: Locator::Doc { path },
                unreachable,
            },
        }
    }
}

/// A place in the code worth reading for this issue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeItem {
    /// An entry of a `dit-map` in a page linked with the issue.
    Pinned {
        /// The file to copy first, then where to change.
        targets: Vec<Pointer>,
        targets_omitted: usize,
        /// Where not to make the change, as written: `root:glob`.
        never: Vec<String>,
        why: Option<String>,
        map: String,
        task: String,
        health: &'static str,
        source: Locator,
    },
    /// A file answering words of the title.
    TitleMatch {
        target: Pointer,
        terms: usize,
        users: usize,
        generated: bool,
    },
}

/// The first lines of the issue's body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodySection {
    pub total: usize,
    pub shown: usize,
    pub text: String,
    pub more: Vec<FollowUp>,
}

/// One entry of a section, in both forms.
trait Entry: Sized {
    fn json(&self) -> Value;
    /// A smaller form to show when the whole does not fit.
    fn shorter(&self) -> Option<Self> {
        None
    }
    /// One line, without its indentation or line ending.
    fn text(&self) -> String;
    /// Authored text of several lines to show below that line.
    fn whole(&self) -> Option<&str> {
        None
    }
}

/// A token is four bytes of compact JSON, rounded up, so nothing is free —
/// an estimate, the same for every reader and in both output forms.
fn token_cost(value: &Value) -> usize {
    value.to_string().len().div_ceil(4)
}

/// The budget as it is spent. It only ever goes down.
struct Purse {
    remaining: usize,
    /// Something did not fit.
    cut: bool,
}

impl Purse {
    fn pay(&mut self, value: &Value) -> bool {
        let cost = token_cost(value);
        let fits = cost <= self.remaining;
        if fits {
            self.remaining -= cost;
        } else {
            self.cut = true;
        }
        fits
    }

    /// Show each comment whose excerpt is cut in full, newest first, where it
    /// fits. One that is too long does not keep an older one out, and one no
    /// budget can hold does not count as cut by this one.
    fn fill_comments(&mut self, shown: &mut [CommentItem], comments: &[Comment]) {
        for item in shown.iter_mut().filter(|item| item.excerpt_truncated) {
            let whole = comments.iter().find(|c| c.id == item.id);
            item.text = whole
                .map(|c| c.body.trim())
                .filter(|text| {
                    let text = Value::from(*text);
                    token_cost(&text) <= MAX_BUDGET && self.pay(&text)
                })
                .map(str::to_owned);
        }
    }

    /// Show `items` in order until one does not fit; that one and all after
    /// it are counted, so what is shown is always the front of the list.
    fn fill<T: Entry>(&mut self, items: Vec<T>, limit: usize, more: Vec<FollowUp>) -> Section<T> {
        let total = items.len();
        let within = total.min(limit);
        let mut shown = Vec::new();
        for item in items.into_iter().take(limit) {
            if self.pay(&item.json()) {
                shown.push(item);
                continue;
            }
            match item.shorter() {
                Some(shorter) if self.pay(&shorter.json()) => shown.push(shorter),
                _ => break,
            }
        }
        Section {
            reason: None,
            total: Some(total),
            omitted_budget: within - shown.len(),
            items: shown,
            incomplete: false,
            omitted_limit: total - within,
            more: if total == 0 { Vec::new() } else { more },
        }
    }

    fn fill_body(&mut self, body: &str, more: Vec<FollowUp>) -> BodySection {
        let total = body.lines().count();
        let lines: Vec<&str> = body
            .lines()
            .take_while(|line| self.pay(&Value::from(*line)))
            .collect();
        BodySection {
            total,
            shown: lines.len(),
            text: lines.join("\n"),
            more: if total == 0 { Vec::new() } else { more },
        }
    }
}

/// The issue and comment files at HEAD that do not parse. The index holds
/// nothing of them, which must not read as there being nothing.
pub(crate) struct BrokenFiles {
    paths: Vec<String>,
    layout: DataLayout,
}

impl BrokenFiles {
    /// How many of them are issues.
    pub(crate) fn issues(&self) -> usize {
        self.paths
            .iter()
            .filter(|path| dit_model::looks_like_issue_body(path, self.layout))
            .count()
    }

    /// Whether this issue's own file is one of them.
    fn holds_issue(&self, id: &IssueId) -> bool {
        let prefix = dit_store::Layout::issue_folder_prefix(id);
        self.paths.iter().any(|path| {
            dit_model::looks_like_issue_body(path, self.layout)
                && path
                    .rsplit('/')
                    .nth(1)
                    .is_some_and(|f| f.starts_with(&prefix))
        })
    }

    /// How many comments of the issue whose file is `issue_path` are.
    fn comments_of(&self, issue_path: &str) -> usize {
        let folder = issue_path.rsplit_once('/').map_or("", |(dir, _)| dir);
        let comments = format!("{folder}/comments/");
        self.paths
            .iter()
            .filter(|p| p.starts_with(&comments))
            .count()
    }
}

/// The first `max` characters, and whether any were cut.
pub(crate) fn clip(text: &str, max: usize) -> (String, bool) {
    let mut chars = text.chars();
    let kept: String = chars.by_ref().take(max).collect();
    (kept, chars.next().is_some())
}

/// The issue's comments, newest first; `comments` is oldest first.
fn comment_items(issue: &IssueId, comments: &[Comment]) -> Vec<CommentItem> {
    comments
        .iter()
        .rev()
        .map(|c| {
            // The start of the whole comment on one line: its first line
            // alone is often a greeting or "Update after the call:".
            let words: Vec<&str> = c.body.split_whitespace().collect();
            let (excerpt, excerpt_truncated) = clip(&words.join(" "), EXCERPT_CHARS);
            CommentItem {
                issue: *issue,
                id: c.id,
                author: clip(&c.author, NAME_CHARS).0,
                at: c.created.clone(),
                reply_to: c.reply_to,
                excerpt: Some(excerpt),
                excerpt_truncated,
                text: None,
            }
        })
        .collect()
}

impl Dit {
    /// The context page as text: [`Dit::issue_context`] at the current time,
    /// with a budget above the maximum lowered to it.
    pub fn ai_page(&self, reference: &str, budget: usize) -> Result<String, DitError> {
        self.issue_context(&ContextRequest::new(reference, budget.min(MAX_BUDGET)))?
            .to_text()
    }

    /// One issue and what surrounds it, within a budget, from the index as it
    /// stands. `index` in the answer says which commit that is, and whether
    /// it is HEAD. A reference naming several issues is refused.
    pub fn issue_context(&self, request: &ContextRequest) -> Result<IssueContext, DitError> {
        if request.budget > MAX_BUDGET {
            return Err(DitError::Refuse(format!(
                "the budget is {MIN_BUDGET} to {MAX_BUDGET} tokens"
            )));
        }
        let (finish, index) = self.observed(|revision| self.assemble(request, revision))?;
        Ok(finish(index))
    }

    /// [`Dit::issue_context`] from an index that matches HEAD: catches up
    /// first and tries again while something moves, then fails with
    /// [`DitError::NotCurrent`] rather than answer from an older state.
    pub fn issue_context_current(
        &mut self,
        request: &ContextRequest,
    ) -> Result<IssueContext, DitError> {
        self.settled(|dit| dit.issue_context(request), |page| &page.index)
    }

    /// Read every section and spend the budget over them, in the order a
    /// reader needs them. The snapshot is only known once the read is over,
    /// so the answer waits for it.
    fn assemble(
        &self,
        request: &ContextRequest,
        revision: Option<&str>,
    ) -> Result<impl FnOnce(IndexSnapshot) -> IssueContext, DitError> {
        let id = self.resolve(&request.reference)?;
        let hit = self
            .index
            .get_issue(&id)?
            .ok_or_else(|| DitError::NotFound(request.reference.clone()))?;
        let issue = &hit.issue;
        let workspace = request.workspace.clone();
        let command = |rest: &[&str]| FollowUp::dit(workspace.as_deref(), rest);
        let show = command(&["issue", "show", id.as_str()]);
        let around = command(&["issue", "related", id.as_str(), "--depth", "2"]);

        let mut purse = Purse {
            remaining: request.budget,
            cut: false,
        };
        let relations = self.relations(&id)?;
        let mut pages = Pages::at(self, revision);
        // What the issue says to read first is read before the limit on pages
        // is spent on anything else.
        let written = brief::read(issue);
        pages.read(&brief::pages_named(&written))?;
        let decisions::Decisions {
            items: decisions,
            conflicts,
            conflicts_omitted,
        } = self.decisions_around(&id, &relations, &mut pages)?;
        let broken = self.broken_files()?;
        let (related, unresolved_links) =
            self.related_items(&relations, &decisions, &pages, &broken);
        let (pages_not_read, pages_unreadable) = (pages.not_read(), pages.unreadable());

        let roots = self.code_root_views()?;
        let ai_context = AiContextSection::new(
            written,
            &pages,
            &decisions,
            &root_states(&roots),
            &mut purse,
            command(&["issue", "context", "show", id.as_str()]),
        );
        let blockers = purse.fill(
            self.blocker_items(issue, &broken, request.now)?,
            MAX_BLOCKERS,
            vec![show.clone(), around.clone()],
        );
        let decisions = match revision {
            Some(_) => {
                let mut section = purse.fill(decisions, MAX_DECISIONS, vec![show.clone()]);
                section.incomplete = pages_not_read + pages_unreadable > 0;
                section
            }
            None => Section::unavailable("no_revision", vec![show.clone()]),
        };
        let discussion = self.comments(&id)?;
        let comments_unreadable = broken.comments_of(&hit.path);
        // `reindex` names each file it skips, and why.
        let find_broken = (comments_unreadable > 0).then(|| command(&["reindex"]));
        let mut questions = purse.fill(
            self.question_items(issue, &discussion),
            MAX_QUESTIONS,
            vec![show.clone()],
        );
        let mut comments = purse.fill(
            comment_items(&id, &discussion),
            MAX_COMMENTS,
            vec![show.clone()],
        );
        questions.incomplete = comments_unreadable > 0;
        comments.incomplete = comments_unreadable > 0;
        questions.more.extend(find_broken.clone());
        comments.more.extend(find_broken);
        let body = purse.fill_body(&issue.body, vec![show.clone()]);
        let related = purse.fill(related, MAX_RELATED, vec![around, show]);
        let CodeSection {
            items: code,
            roots: code_roots,
            roots_omitted: code_roots_omitted,
            maps_unreadable: code_maps_unreadable,
        } = self.code_section(roots, &issue.title, &relations, &mut purse, command)?;
        // Last, so a long comment never takes the room of another section.
        purse.fill_comments(&mut comments.items, &discussion);

        let next = request
            .budget
            .saturating_mul(2)
            .clamp(DEFAULT_BUDGET, MAX_BUDGET);
        let next = (purse.cut && request.budget < MAX_BUDGET).then_some(next);
        let budget = BudgetReport {
            requested: request.budget,
            used: request.budget - purse.remaining,
            next,
            retry: next
                .map(|next| command(&["ai", "page", id.as_str(), "--budget", &next.to_string()])),
        };
        let issue_view = self.context_issue(issue, request);
        let readiness = self.context_readiness(issue)?;
        Ok(move |index| IssueContext {
            workspace,
            index,
            issue: issue_view,
            readiness,
            budget,
            ai_context,
            blockers,
            decisions,
            conflicts,
            conflicts_omitted,
            pages_not_read,
            pages_unreadable,
            questions,
            comments,
            comments_unreadable,
            body,
            related,
            unresolved_links,
            code,
            code_roots,
            code_roots_omitted,
            code_maps_unreadable,
        })
    }

    /// What the index had to leave out.
    pub(crate) fn broken_files(&self) -> Result<BrokenFiles, DitError> {
        Ok(BrokenFiles {
            paths: self
                .unreadable_files()?
                .into_iter()
                .map(|f| f.path)
                .collect(),
            layout: self.layout(),
        })
    }

    fn context_issue(&self, issue: &Issue, request: &ContextRequest) -> ContextIssue {
        let (title, title_truncated) = clip(&issue.title, TITLE_CHARS);
        let permalink_path = match &request.workspace {
            Some(name) => format!("/w/{name}/#/issue/{}", issue.id.as_str()),
            None => format!("/#/issue/{}", issue.id.as_str()),
        };
        ContextIssue {
            id: issue.id,
            number: issue.number,
            title,
            title_truncated,
            kind: issue.kind,
            status: clip(&issue.status, NAME_CHARS).0,
            priority: issue.priority,
            lane: issue.lane.as_deref().map(|l| clip(l, NAME_CHARS).0),
            assignees: issue
                .assignees
                .iter()
                .take(MAX_NAMES)
                .map(|a| clip(a, NAME_CHARS).0)
                .collect(),
            assignees_omitted: issue.assignees.len().saturating_sub(MAX_NAMES),
            claim: ClaimView::of(issue, request.now, self.claim_ttl_minutes()),
            permalink_url: request
                .base_url
                .as_ref()
                .map(|base| format!("{}{permalink_path}", base.trim_end_matches('/'))),
            permalink_path,
        }
    }

    fn context_readiness(&self, issue: &Issue) -> Result<ContextReadiness, DitError> {
        let rules = &self.workflow.coordination.readiness;
        Ok(ContextReadiness {
            state: self.readiness_of(issue)?,
            gate: rules.gate.clone(),
            pick_from: rules.pick_from,
            proof: rules.proof,
            env: issue.env.as_deref().map(|e| clip(e, NAME_CHARS).0),
        })
    }

    /// Every blocker with its verdict, the ones needing a person first.
    fn blocker_items(
        &self,
        issue: &Issue,
        broken: &BrokenFiles,
        now: OffsetDateTime,
    ) -> Result<Vec<BlockerItem>, DitError> {
        let mut items = Vec::new();
        for id in &issue.blocked_by {
            let found = self.index.get_issue(id)?.map(|hit| hit.issue);
            let status = found.as_ref().map(|b| b.status.as_str());
            items.push(BlockerItem {
                id: *id,
                state: dit_model::blocker_state(status, &self.workflow, None),
                unreadable: found.is_none() && broken.holds_issue(id),
                found: found.map(|b| BlockerFacts {
                    number: b.number,
                    claim: ClaimView::of(&b, now, self.claim_ttl_minutes()),
                    title: clip(&b.title, TITLE_CHARS).0,
                    status: clip(&b.status, NAME_CHARS).0,
                    lane: b.lane.map(|l| clip(&l, NAME_CHARS).0),
                }),
            });
        }
        items.sort_by_key(|b| {
            let rank = match b.state {
                BlockerState::Missing => 0,
                BlockerState::Cancelled => 1,
                BlockerState::Waiting => 2,
                BlockerState::Satisfied => 3,
            };
            (rank, b.id)
        });
        Ok(items)
    }

    /// The issue's unanswered threads, newest activity first — the lane
    /// inbox's rule and order, for one issue.
    fn question_items(&self, issue: &Issue, comments: &[Comment]) -> Vec<QuestionItem> {
        let mut items: Vec<QuestionItem> = self
            .unanswered(issue, comments)
            .into_iter()
            .map(|(root, thread)| {
                let last = thread.last().unwrap_or(&root);
                QuestionItem {
                    issue: issue.id,
                    root: root.id,
                    author: clip(&root.author, NAME_CHARS).0,
                    last_author: clip(&last.author, NAME_CHARS).0,
                    last_at: last.created.clone(),
                    replies: thread.len().saturating_sub(1),
                }
            })
            .collect();
        items.sort_by(|a, b| (&b.last_at, b.root).cmp(&(&a.last_at, a.root)));
        items
    }

    /// What the issue relates to besides its blockers and decisions, which
    /// have their own sections, and how many of its links lead nowhere known.
    fn related_items(
        &self,
        relations: &IssueRelations,
        decisions: &[DecisionItem],
        pages: &Pages<'_>,
        broken: &BrokenFiles,
    ) -> (Vec<RelatedItem>, usize) {
        let own = relations.issue.id;
        // Keyed by what makes two entries the same, in the order shown.
        let mut found: BTreeMap<(Relation, Locator), RelatedItem> = BTreeMap::new();
        let mut add = |item: RelatedItem| {
            found
                .entry((item.relation, item.pointer.locator.clone()))
                .or_insert(item);
        };
        for (relation, issues) in [
            (Relation::Epic, relations.epic.as_slice()),
            (Relation::Child, &relations.children),
            (Relation::Blocks, &relations.blocks),
            (Relation::FedBy, &relations.fed_by),
            (Relation::Feeds, &relations.feeds),
        ] {
            for issue in issues {
                add(RelatedItem::issue(relation, issue, broken));
            }
        }
        // A link to or from a blocker says nothing its own section does not.
        let listed = |issue: &IssueBrief| {
            issue.id == own || relations.blocked_by.iter().any(|b| b.id == issue.id)
        };
        let is_decision = |page: &str| decisions.iter().any(|d| d.path == page);
        let mut unresolved: BTreeSet<&str> = BTreeSet::new();
        for link in &relations.links_out {
            match (&link.issue, decisions::page_path(&link.target)) {
                (Some(issue), _) if listed(issue) => {}
                (Some(issue), _) => add(RelatedItem::issue(Relation::LinksTo, issue, broken)),
                (None, Some(page)) if is_decision(&page) => {}
                (None, Some(page)) => add(RelatedItem::page(Relation::LinksTo, page, pages)),
                (None, None) => {
                    unresolved.insert(&link.target);
                }
            }
        }
        for link in &relations.links_in {
            match (&link.issue, link.comment, &link.page) {
                (Some(issue), Some(comment), _) => add(RelatedItem {
                    relation: Relation::LinkedFrom,
                    pointer: Pointer::to(Locator::Comment {
                        id: comment,
                        issue: issue.id,
                    }),
                    number: None,
                    title: None,
                    status: None,
                    doc_kind: None,
                }),
                (Some(issue), None, _) if listed(issue) => {}
                (Some(issue), None, _) => {
                    add(RelatedItem::issue(Relation::LinkedFrom, issue, broken))
                }
                (None, _, Some(source)) => match self.page_at(source) {
                    Some(page) if !is_decision(&page) => {
                        add(RelatedItem::page(Relation::LinkedFrom, page, pages));
                    }
                    _ => {}
                },
                (None, _, None) => {}
            }
        }
        (found.into_values().collect(), unresolved.len())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_four_bytes_rounded_up_and_nothing_is_free() {
        for (line, cost) in [("", 1), ("ab", 1), ("abc", 2), ("下", 2)] {
            assert_eq!(token_cost(&Value::from(line)), cost, "{line:?}");
        }
    }
}
