//! The two forms of a context page. The JSON keys are a contract with
//! programs, listed in `docs/plans/structured-issue-context.md`; the text is
//! for people and may change between releases.

use dit_model::{
    disturbs_a_line, AiContext, AiContextProblem, AiContextRead, BlockerState, Readiness,
    AI_CONTEXT_VERSION,
};
use serde_json::{json, Map, Value};

use super::{
    availability, clip, AiContextSection, AiContextStart, Availability, BlockerItem, ClaimState,
    ClaimView, CodeItem, CodeRootState, CodeRootView, CommentItem, ConflictKind, DecisionConflict,
    DecisionItem, DecisionState, DocPointer, Entry, IssueContext, LinkedBy, Locator, Pointer,
    QuestionItem, RelatedItem, Relation, Section, Unreachable, DEFAULT_BUDGET, MAX_BUDGET,
    MAX_CONTEXT_BYTES, MAX_NAMES, MIN_BUDGET, NAME_CHARS,
};
use crate::{DitError, FollowUp, IndexSnapshot, IndexState};

/// The name and version of the JSON form. A reader ignores keys it does not
/// know; the version rises only when one is removed or changes meaning.
pub const CONTEXT_SCHEMA: &str = "dit.issue-context";
pub const CONTEXT_VERSION: u32 = 1;
/// The most problems of an AI context one answer names.
const MAX_PROBLEMS: usize = 8;

impl IssueContext {
    /// The versioned form for programs. Every key is always present; one
    /// with nothing to say is `null`.
    pub fn to_json(&self) -> Result<Value, DitError> {
        let issue = &self.issue;
        let id = Locator::Issue { id: issue.id };
        let mut body = section_json(
            availability(Some(self.body.total), self.body.shown),
            None,
            Some(self.body.total),
            self.body.shown,
            (self.body.total - self.body.shown, 0),
            &self.body.more,
        );
        body.insert("unit".into(), json!("lines"));
        body.insert("text".into(), json!(self.body.text));
        body.insert("source".into(), id.json());
        let mut comments = list_json(&self.comments);
        comments.insert("order".into(), json!("newest_first"));
        comments.insert("unreadable".into(), json!(self.comments_unreadable));
        let mut decisions = list_json(&self.decisions);
        decisions.insert(
            "conflicts".into(),
            self.conflicts.iter().map(DecisionConflict::json).collect(),
        );
        decisions.insert("conflicts_omitted".into(), json!(self.conflicts_omitted));
        decisions.insert("pages_unreadable".into(), json!(self.pages_unreadable));
        decisions.insert("pages_not_read".into(), json!(self.pages_not_read));
        let mut related = list_json(&self.related);
        related.insert("unresolved_links".into(), json!(self.unresolved_links));
        let mut code = list_json(&self.code);
        code.insert(
            "roots".into(),
            self.code_roots.iter().map(CodeRootView::json).collect(),
        );
        code.insert("roots_omitted".into(), json!(self.code_roots_omitted));
        code.insert("maps_unreadable".into(), json!(self.code_maps_unreadable));
        let page = json!({
            "schema": CONTEXT_SCHEMA,
            "version": CONTEXT_VERSION,
            "workspace": { "name": self.workspace },
            "index": self.index.json(),
            "issue": {
                "id": issue.id.as_str(),
                "short_ref": issue.id.short_ref().as_str(),
                "number": issue.number,
                "title": issue.title,
                "title_truncated": issue.title_truncated,
                "kind": issue.kind.as_str(),
                "status": issue.status,
                "priority": issue.priority.map(|p| p.as_str()),
                "lane": issue.lane,
                "assignees": issue.assignees,
                "assignees_omitted": issue.assignees_omitted,
                "claim": issue.claim.as_ref().map(ClaimView::json),
                "locator": id.json(),
                "permalink": { "path": issue.permalink_path, "url": issue.permalink_url },
            },
            "readiness": self.readiness_json(),
            "budget": {
                "unit": "tokens",
                "requested": self.budget.requested,
                "used": self.budget.used,
                "min": MIN_BUDGET,
                "default": DEFAULT_BUDGET,
                "max": MAX_BUDGET,
                "max_bytes": MAX_CONTEXT_BYTES,
                "next": self.budget.next,
                "retry": self.budget.retry.as_ref().map(FollowUp::json),
            },
            "sections": {
                "ai_context": self.ai_context.json(&id),
                "blockers": list_json(&self.blockers),
                "decisions": decisions,
                "questions": list_json(&self.questions),
                "comments": comments,
                "body": body,
                "related": related,
                "code": code,
            },
        });
        within_cap(page.to_string().len())?;
        Ok(page)
    }

    fn readiness_json(&self) -> Value {
        let judged = &self.readiness;
        let (unproven, unproven_omitted) = unproven_names(&judged.state);
        json!({
            "state": readiness_word(&judged.state),
            "gate": clip(judged.gate.as_str(), NAME_CHARS).0,
            "pick_from": judged.pick_from.as_str(),
            "proof": judged.proof.as_str(),
            "unproven_scenarios": unproven,
            "unproven_omitted": unproven_omitted,
            "env": judged.env,
        })
    }

    /// The form for people: the same selection, one line per item.
    pub fn to_text(&self) -> Result<String, DitError> {
        let mut out = String::new();
        self.header_text(&mut out);
        self.ai_context.text(&mut out);
        list_text(&self.blockers, &mut out, "waits on");
        list_text(&self.decisions, &mut out, "decisions that apply");
        for conflict in &self.conflicts {
            line(&mut out, &format!("  conflict: {}", conflict.text()));
        }
        if self.conflicts_omitted > 0 {
            out.push_str(&format!("  +{} more conflicts\n", self.conflicts_omitted));
        }
        for (count, why) in [
            (self.pages_not_read, "not read"),
            (self.pages_unreadable, "that do not parse"),
        ] {
            if count > 0 {
                out.push_str(&format!(
                    "  {count} linked pages {why}; a decision among them is not listed\n"
                ));
            }
        }
        list_text(&self.questions, &mut out, "open questions");
        list_text(&self.comments, &mut out, "comments, newest first");
        let cut = |c: &&CommentItem| c.excerpt_truncated && c.text.is_none();
        let cut = self.comments.items.iter().filter(cut).count();
        if cut > 0 {
            out.push_str(&format!(
                "  {} cut short{}\n",
                plural(cut, "comment"),
                first_command(&self.comments.more)
            ));
        }
        if self.comments_unreadable > 0 {
            let files = plural(self.comments_unreadable, "comment file");
            let name_them = self.comments.more.last();
            let name_them = name_them.map(|f| format!(": {}", f.shell()));
            out.push_str(&format!(
                "  {files} cannot be read{}\n",
                name_them.unwrap_or_default()
            ));
        }
        self.body_text(&mut out);
        list_text(&self.related, &mut out, "related");
        list_text(&self.code, &mut out, "code to read");
        for root in &self.code_roots {
            let refresh = match root.state {
                CodeRootState::Indexed => continue,
                CodeRootState::Confined => None,
                // The section's last follow-up, whenever a root needs it.
                CodeRootState::NotIndexed => self.code.more.last(),
            };
            let refresh = refresh.map(|f| format!(" — {}", f.shell()));
            line(
                &mut out,
                &format!("  {}{}", root.text(), refresh.unwrap_or_default()),
            );
        }
        if self.code_maps_unreadable > 0 {
            let check = ["code", "check"].map(str::to_owned);
            let maps = plural(self.code_maps_unreadable, "code map");
            let check = self.code.more.iter().find(|f| f.argv.ends_with(&check));
            out.push_str(&format!(
                "  {maps} in a linked page cannot be read{}\n",
                check
                    .map(|f| format!(": {}", f.shell()))
                    .unwrap_or_default()
            ));
        }
        if let Some(retry) = &self.budget.retry {
            out.push_str(&format!(
                "\nbudget {}/{} tokens — more: {}\n",
                self.budget.used,
                self.budget.requested,
                retry.shell()
            ));
        }
        within_cap(out.len())?;
        Ok(out)
    }

    fn header_text(&self, out: &mut String) {
        let issue = &self.issue;
        let assignees = match issue.assignees.as_slice() {
            [] => String::new(),
            names => format!(", {}", names.join(", ")),
        };
        line(
            out,
            &format!(
                "{} {} — {}{}{assignees}",
                handle(issue.number, &issue.id),
                issue.title,
                issue.status,
                lane_text(&issue.lane),
            ),
        );
        line(
            out,
            &format!(
                "id {} · {} · {}",
                issue.id.as_str(),
                issue.id.short_ref(),
                issue
                    .permalink_url
                    .as_ref()
                    .unwrap_or(&issue.permalink_path)
            ),
        );
        if self.index.state != IndexState::Current {
            line(
                out,
                &format!(
                    "index: {} — indexed {}, HEAD {}",
                    self.index.state.as_str(),
                    short_commit(&self.index.revision),
                    short_commit(&self.index.head)
                ),
            );
        }
        let claim = issue
            .claim
            .as_ref()
            .map(|c| format!(" · {}", c.text()))
            .unwrap_or_default();
        let judged = &self.readiness;
        if judged.state != Readiness::NotPickable || issue.claim.is_some() {
            let needs = match &judged.state {
                Readiness::Unproven { scenarios } => {
                    let names: Vec<String> = scenarios
                        .iter()
                        .take(MAX_NAMES)
                        .map(|s| clip(s, NAME_CHARS).0)
                        .collect();
                    format!(": {}", names.join(", "))
                }
                _ => String::new(),
            };
            line(
                out,
                &format!(
                    "readiness: {} (gate {}){needs}{claim}",
                    readiness_word(&judged.state),
                    clip(judged.gate.as_str(), NAME_CHARS).0
                ),
            );
        }
    }

    fn body_text(&self, out: &mut String) {
        let body = &self.body;
        if body.shown > 0 {
            out.push('\n');
            // The bar tells authored lines from the page's own, so a body
            // cannot pass for a section or a command DIT suggests.
            for text in body.text.split('\n') {
                line(out, &format!("  | {text}"));
            }
        }
        let cut = body.total - body.shown;
        if cut > 0 {
            if body.shown == 0 {
                out.push('\n');
            }
            out.push_str(&format!(
                "  +{cut} body lines over budget{}\n",
                first_command(&body.more)
            ));
        }
    }
}

/// What an AI context says, with where the places it names lead.
pub(super) fn content_json(context: &AiContext, start: &AiContextStart) -> Value {
    json!({
        "summary": context.summary(),
        "acceptance": context.acceptance(),
        "out_of_scope": context.out_of_scope(),
        "docs": start.docs.iter().map(DocPointer::json).collect::<Vec<_>>(),
        "code": start.code.iter().map(|at| at.json_with(json!({}))).collect::<Vec<_>>(),
    })
}

fn problem_json(problem: &AiContextProblem) -> Value {
    json!({
        "field": problem.field.as_str(),
        "item": problem.item,
        "code": problem.kind.as_str(),
    })
}

impl AiContextSection {
    fn json(&self, issue: &Locator) -> Map<String, Value> {
        let (total, version, unknown_keys) = match &self.read {
            AiContextRead::Absent => (Some(0), None, 0),
            AiContextRead::Present { unknown_keys, .. } => {
                (Some(1), Some(AI_CONTEXT_VERSION), unknown_keys.len())
            }
            AiContextRead::Invalid { .. } | AiContextRead::Unsupported { .. } => (None, None, 0),
        };
        let shown = usize::from(self.start.is_some());
        let state = self.read.state();
        let mut out = section_json(
            availability(total, shown),
            total.is_none().then_some(state),
            total,
            shown,
            (total.map_or(0, |total| total - shown), 0),
            &self.more,
        );
        let problems = self.problems();
        out.extend([
            ("state".to_owned(), json!(state)),
            ("version".to_owned(), json!(version)),
            (
                "version_written".to_owned(),
                match &self.read {
                    AiContextRead::Unsupported { version } => json!(version),
                    _ => Value::Null,
                },
            ),
            ("unknown_keys".to_owned(), json!(unknown_keys)),
            (
                "problems".to_owned(),
                problems
                    .iter()
                    .take(MAX_PROBLEMS)
                    .map(problem_json)
                    .collect(),
            ),
            (
                "problems_omitted".to_owned(),
                json!(problems.len().saturating_sub(MAX_PROBLEMS)),
            ),
            ("source".to_owned(), issue.json()),
            ("content".to_owned(), self.content().into()),
        ]);
        out
    }

    fn content(&self) -> Option<Value> {
        match (&self.read, &self.start) {
            (AiContextRead::Present { context, .. }, Some(start)) => {
                Some(content_json(context, start))
            }
            _ => None,
        }
    }

    fn problems(&self) -> &[AiContextProblem] {
        match &self.read {
            AiContextRead::Invalid { problems } => problems,
            _ => &[],
        }
    }

    fn text(&self, out: &mut String) {
        let (context, unknown_keys) = match &self.read {
            AiContextRead::Absent => return out.push_str("\nai context: none written\n"),
            AiContextRead::Invalid { problems } => {
                let named: Vec<String> = problems
                    .iter()
                    .take(MAX_PROBLEMS)
                    .map(ToString::to_string)
                    .collect();
                return out.push_str(&format!(
                    "\nai context: cannot be read ({}{}){}\n",
                    named.join("; "),
                    and_more(problems.len() - named.len()),
                    first_command(&self.more)
                ));
            }
            AiContextRead::Unsupported { version } => {
                out.push('\n');
                return line(
                    out,
                    &format!(
                        "ai context: written for version {version}, which this DIT does not read"
                    ),
                );
            }
            AiContextRead::Present {
                context,
                unknown_keys,
            } => (context, unknown_keys.len()),
        };
        let Some(start) = &self.start else {
            return out.push_str(&format!(
                "\nai context: written, over budget{}\n",
                first_command(&self.more)
            ));
        };
        out.push_str("\nai context, written by the issue's authors:\n");
        // The bar tells authored lines from the page's own, as in the body.
        let mut authored = |text: &str| line(out, &format!("  | {text}"));
        authored(&format!("summary: {}", context.summary()));
        let start: Vec<String> = start
            .docs
            .iter()
            .map(DocPointer::text)
            .chain(start.code.iter().map(Pointer::text))
            .collect();
        for (label, items) in [
            ("done when", context.acceptance()),
            ("out of scope", context.out_of_scope()),
            ("read first", &start),
        ] {
            if !items.is_empty() {
                authored(&format!("{label}:"));
            }
            for item in items {
                authored(&format!("  - {item}"));
            }
        }
        if unknown_keys > 0 {
            let fields = plural(unknown_keys, "field");
            out.push_str(&format!("  +{fields} this DIT does not show\n"));
        }
    }
}

impl DocPointer {
    fn json(&self) -> Value {
        self.pointer.json_with(json!({
            "title": self.title,
            "doc_kind": self.doc_kind,
            "decision_state": self.decision_state.map(DecisionState::as_str),
        }))
    }

    fn text(&self) -> String {
        let title = self.title.as_ref().map(|t| format!(" — {t}"));
        let state = self
            .decision_state
            .map(|state| format!(" (decision, {})", state.as_str()));
        format!(
            "{}{}{}",
            self.pointer.text(),
            title.unwrap_or_default(),
            state.unwrap_or_default()
        )
    }
}

/// The scenarios a proof is missing for, sorted, and how many more there are.
pub(crate) fn unproven_names(readiness: &Readiness) -> (Vec<String>, usize) {
    let Readiness::Unproven { scenarios } = readiness else {
        return (Vec::new(), 0);
    };
    let mut names: Vec<String> = scenarios.iter().map(|s| clip(s, NAME_CHARS).0).collect();
    names.sort();
    names.truncate(MAX_NAMES);
    let omitted = scenarios.len() - names.len();
    (names, omitted)
}

/// The published cap. The budget and the cuts keep every answer below it;
/// this keeps the promise if a later field forgets to be cut.
fn within_cap(len: usize) -> Result<(), DitError> {
    if len > MAX_CONTEXT_BYTES {
        return Err(DitError::Refuse(format!(
            "the context is larger than {MAX_CONTEXT_BYTES} bytes — lower --budget"
        )));
    }
    Ok(())
}

/// Add one line.
fn line(out: &mut String, text: &str) {
    out.push_str(&one_line(text));
    out.push('\n');
}

/// Text for one line of a terminal. Control characters, line
/// separators and the controls that reorder text become spaces: authored text
/// must not be able to forge a line or drive the terminal.
pub fn one_line(text: &str) -> String {
    text.chars()
        .map(|c| if disturbs_a_line(c) { ' ' } else { c })
        .collect()
}

/// `#12`, or the short ref of an issue that has no number yet.
fn handle(number: Option<u32>, id: &dit_model::IssueId) -> String {
    number.map_or_else(|| id.short_ref().to_string(), |n| format!("#{n}"))
}

/// The start of a comment's id — what `dit issue comment --reply` takes.
fn comment_handle(id: &dit_model::IssueId) -> String {
    clip(id.as_str(), 10).0
}

fn lane_text(lane: &Option<String>) -> String {
    lane.as_ref()
        .map(|l| format!(", lane {l}"))
        .unwrap_or_default()
}

fn short_commit(sha: &Option<String>) -> String {
    sha.as_ref()
        .map_or_else(|| "none".to_owned(), |sha| clip(sha, 12).0)
}

fn plural(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// How a list cut at its limit ends.
fn and_more(omitted: usize) -> String {
    match omitted {
        0 => String::new(),
        n => format!(" and {n} more"),
    }
}

fn first_command(more: &[FollowUp]) -> String {
    more.first()
        .map(|f| format!(": {}", f.shell()))
        .unwrap_or_default()
}

fn readiness_word(readiness: &Readiness) -> &'static str {
    match readiness {
        Readiness::Ready => "ready",
        Readiness::NotPickable => "not_pickable",
        Readiness::Blocked { .. } => "blocked",
        Readiness::Unproven { .. } => "unproven",
    }
}

fn blocker_word(state: BlockerState) -> &'static str {
    match state {
        BlockerState::Missing => "missing",
        BlockerState::Cancelled => "cancelled",
        BlockerState::Waiting => "waiting",
        BlockerState::Satisfied => "satisfied",
    }
}

fn section_json(
    availability: Availability,
    reason: Option<&str>,
    total: Option<usize>,
    shown: usize,
    (over_budget, over_limit): (usize, usize),
    more: &[FollowUp],
) -> Map<String, Value> {
    let availability = match availability {
        Availability::Complete => "complete",
        Availability::Partial => "partial",
        Availability::Omitted => "omitted",
        Availability::Unavailable => "unavailable",
    };
    Map::from_iter([
        ("availability".to_owned(), json!(availability)),
        ("reason".to_owned(), json!(reason)),
        ("total".to_owned(), json!(total)),
        ("shown".to_owned(), json!(shown)),
        (
            "omitted".to_owned(),
            json!({ "budget": over_budget, "limit": over_limit }),
        ),
        ("more".to_owned(), more.iter().map(FollowUp::json).collect()),
    ])
}

fn list_json<T: Entry>(list: &Section<T>) -> Map<String, Value> {
    section_items_json(list, Entry::json)
}

/// A section as every JSON answer spells it, each item written by `json`.
pub(crate) fn section_items_json<T>(
    list: &Section<T>,
    json: impl Fn(&T) -> Value,
) -> Map<String, Value> {
    let mut out = section_json(
        list.availability(),
        list.reason,
        list.total,
        list.items.len(),
        (list.omitted_budget, list.omitted_limit),
        &list.more,
    );
    out.insert("items".to_owned(), list.items.iter().map(json).collect());
    out
}

fn list_text<T: Entry>(list: &Section<T>, out: &mut String, label: &str) {
    let shown = list.items.len();
    let left_out = format!(
        "({} over budget, {} over the limit){}",
        list.omitted_budget,
        list.omitted_limit,
        first_command(&list.more)
    );
    match (list.availability(), list.total) {
        (Availability::Unavailable, _) | (_, None) => {
            let reason = list.reason.unwrap_or("unknown");
            out.push_str(&format!("\n{label}: unavailable ({reason})\n"));
        }
        (Availability::Partial, Some(0)) => {
            out.push_str(&format!(
                "\n{label}: none found, but not everything could be read\n"
            ));
        }
        (_, Some(0)) => {}
        (Availability::Omitted, Some(total)) => {
            out.push_str(&format!("\n{label}: {total} omitted {left_out}\n"));
        }
        (_, Some(total)) => {
            let count = if shown == total {
                total.to_string()
            } else {
                format!("{shown} of {total}")
            };
            out.push_str(&format!("\n{label} ({count}):\n"));
            for item in &list.items {
                line(out, &format!("  {}", item.text()));
                // The bar tells authored lines from the page's own, as in the
                // body.
                for text in item.whole().into_iter().flat_map(|t| t.split('\n')) {
                    line(out, &format!("  | {text}"));
                }
            }
            if shown < total {
                out.push_str(&format!("  +{} more {left_out}\n", total - shown));
            }
        }
    }
}

impl IndexSnapshot {
    pub(crate) fn json(&self) -> Value {
        json!({
            "state": self.state.as_str(),
            "revision": self.revision,
            "head": self.head,
        })
    }
}

impl FollowUp {
    pub(crate) fn json(&self) -> Value {
        json!({ "argv": self.argv, "shell": self.shell() })
    }
}

impl ClaimView {
    fn state_word(&self) -> &'static str {
        match self.state {
            ClaimState::Live => "live",
            ClaimState::Stale => "stale",
            ClaimState::Malformed => "malformed",
        }
    }

    pub(crate) fn json(&self) -> Value {
        json!({
            "by": self.by,
            "at": self.at,
            "expires_at": self.expires_at,
            "state": self.state_word(),
        })
    }

    fn text(&self) -> String {
        let until = match (&self.state, &self.expires_at) {
            (ClaimState::Live, Some(at)) => format!(" until {at}"),
            _ => String::new(),
        };
        format!("claimed by {}, {}{until}", self.by, self.state_word())
    }
}

impl Locator {
    pub(crate) fn json(&self) -> Value {
        match self {
            Locator::Issue { id } => json!({ "kind": "issue", "id": id.as_str() }),
            Locator::Doc { path } => json!({ "kind": "doc", "path": path }),
            Locator::Comment { id, issue } => {
                json!({ "kind": "comment", "id": id.as_str(), "issue": issue.as_str() })
            }
            Locator::Code {
                root,
                path,
                symbol,
                line,
            } => json!({
                "kind": "code",
                "root": root,
                "path": path,
                "symbol": symbol,
                "line": line,
            }),
        }
    }

    fn text(&self) -> String {
        match self {
            Locator::Issue { id } => id.short_ref().to_string(),
            Locator::Doc { path } => path.clone(),
            Locator::Comment { id, issue } => {
                format!("comment {} on {}", comment_handle(id), issue.short_ref())
            }
            Locator::Code { root, path, .. } => format!("{root}:{path}"),
        }
    }
}

impl Pointer {
    /// The locator and its reachability, as every item that points somewhere
    /// carries them.
    fn json_with(&self, fields: Value) -> Value {
        let mut out = json!({
            "locator": self.locator.json(),
            "reachable": self.unreachable.is_none(),
            "unreachable_reason": self.unreachable.map(Unreachable::as_str),
        });
        if let (Value::Object(out), Value::Object(fields)) = (&mut out, fields) {
            out.extend(fields);
        }
        out
    }

    /// The place, and why it cannot be reached when it cannot.
    pub fn text(&self) -> String {
        match self.unreachable {
            Some(why) => format!("{} ({})", self.locator.text(), why.as_str()),
            None => self.locator.text(),
        }
    }
}

impl Unreachable {
    fn as_str(self) -> &'static str {
        match self {
            Unreachable::Missing => "missing",
            Unreachable::Unreadable => "unreadable",
            Unreachable::NotRegistered => "not_registered",
            Unreachable::NotIndexed => "not_indexed",
            Unreachable::Confined => "confined",
        }
    }
}

impl BlockerItem {
    /// An unreadable blocker is judged like a missing one, and is not one.
    fn state_word(&self) -> &'static str {
        if self.unreadable {
            "unreadable"
        } else {
            blocker_word(self.state)
        }
    }
}

impl Entry for BlockerItem {
    fn json(&self) -> Value {
        let found = self.found.as_ref();
        let pointer = Pointer {
            locator: Locator::Issue { id: self.id },
            unreachable: found.is_none().then_some(match self.unreadable {
                true => Unreachable::Unreadable,
                false => Unreachable::Missing,
            }),
        };
        pointer.json_with(json!({
            "short_ref": self.id.short_ref().as_str(),
            "number": found.and_then(|b| b.number),
            "title": found.map(|b| &b.title),
            "status": found.map(|b| &b.status),
            "lane": found.and_then(|b| b.lane.as_ref()),
            "state": self.state_word(),
            "claim": found.and_then(|b| b.claim.as_ref()).map(ClaimView::json),
        }))
    }

    fn text(&self) -> String {
        let state = self.state_word();
        let Some(b) = &self.found else {
            let why = match self.unreadable {
                true => "its file cannot be read",
                false => "not in the index",
            };
            return format!(
                "{state:<10} {} — {why} ({})",
                self.id.short_ref(),
                self.id.as_str()
            );
        };
        let claim = b
            .claim
            .as_ref()
            .map(|c| format!(", {}", c.text()))
            .unwrap_or_default();
        format!(
            "{state:<10} {} {} — {}{}{claim}",
            handle(b.number, &self.id),
            b.title,
            b.status,
            lane_text(&b.lane)
        )
    }
}

impl Entry for DecisionItem {
    fn json(&self) -> Value {
        Pointer::to(Locator::Doc {
            path: self.path.clone(),
        })
        .json_with(json!({
            "title": self.title,
            "authored_status": self.authored_status,
            "linked": self.linked.iter().map(|l| l.as_str()).collect::<Vec<_>>(),
            "applies_to": self.applies_to,
            "state": self.state.as_str(),
            "supersedes": self.supersedes,
            "superseded_by": self.superseded_by,
            "unread_links": self.unread_links,
            "unread_links_omitted": self.unread_links_omitted,
        }))
    }

    fn text(&self) -> String {
        let by = match (self.superseded_by.as_slice(), self.supersedes.as_slice()) {
            ([], []) => String::new(),
            ([], old) => format!(" (supersedes {})", old.join(", ")),
            (new, _) => format!(" (superseded by {})", new.join(", ")),
        };
        let unread = match (self.unread_links.as_slice(), self.unread_links_omitted) {
            ([], _) => String::new(),
            (pages, more) => format!(
                " (may be replaced by a page not read: {}{})",
                pages.join(", "),
                and_more(more)
            ),
        };
        format!(
            "{:<10}  {} — {}{by}{unread}",
            self.state.as_str(),
            self.path,
            self.title
        )
    }
}

impl LinkedBy {
    fn as_str(self) -> &'static str {
        match self {
            LinkedBy::FromIssue => "from_issue",
            LinkedBy::FromPage => "from_page",
            LinkedBy::Successor => "successor",
        }
    }
}

impl DecisionState {
    fn as_str(self) -> &'static str {
        match self {
            DecisionState::Conflict => "conflict",
            DecisionState::Unknown => "unknown",
            DecisionState::Active => "active",
            DecisionState::Superseded => "superseded",
        }
    }
}

impl DecisionConflict {
    fn json(&self) -> Value {
        let kind = match self.kind {
            ConflictKind::CompetingSuccessors => "competing_successors",
            ConflictKind::Cycle => "cycle",
        };
        json!({
            "kind": kind,
            "paths": self.paths,
            "paths_omitted": self.paths_omitted,
            "over": self.over,
        })
    }

    fn text(&self) -> String {
        let what = match &self.over {
            Some(over) => format!("each replace {over}"),
            None => "supersede each other".to_owned(),
        };
        format!(
            "{}{} {what} — no record names a winner; ask the decider",
            self.paths.join(", "),
            and_more(self.paths_omitted)
        )
    }
}

impl Entry for QuestionItem {
    fn json(&self) -> Value {
        Pointer::to(Locator::Comment {
            id: self.root,
            issue: self.issue,
        })
        .json_with(json!({
            "author": self.author,
            "last_author": self.last_author,
            "last_at": self.last_at,
            "replies": self.replies,
        }))
    }

    fn text(&self) -> String {
        format!(
            "{} asked by {} — last {} by {}, {} replies",
            comment_handle(&self.root),
            self.author,
            self.last_at,
            self.last_author,
            self.replies
        )
    }
}

impl Entry for CommentItem {
    fn json(&self) -> Value {
        Pointer::to(Locator::Comment {
            id: self.id,
            issue: self.issue,
        })
        .json_with(json!({
            "author": self.author,
            "at": self.at,
            "reply_to": self.reply_to.as_ref().map(|id| id.as_str()),
            "excerpt": self.excerpt,
            "excerpt_truncated": self.excerpt_truncated,
            "text": self.text,
        }))
    }

    fn shorter(&self) -> Option<CommentItem> {
        Some(CommentItem {
            excerpt: None,
            excerpt_truncated: false,
            ..self.clone()
        })
    }

    fn text(&self) -> String {
        let excerpt = match &self.excerpt {
            Some(_) if self.text.is_some() => ":".to_owned(),
            Some(text) if self.excerpt_truncated => format!(": {text}…"),
            Some(text) => format!(": {text}"),
            None => " (text over budget)".to_owned(),
        };
        let parent = self.reply_to.as_ref().map(comment_handle);
        let parent = parent.map(|p| format!(" -> {p}")).unwrap_or_default();
        format!(
            "{} {} {}{parent}{excerpt}",
            self.at,
            self.author,
            comment_handle(&self.id)
        )
    }

    fn whole(&self) -> Option<&str> {
        self.text.as_deref()
    }
}

impl Relation {
    fn as_str(self) -> &'static str {
        match self {
            Relation::Epic => "epic",
            Relation::Child => "child",
            Relation::Blocks => "blocks",
            Relation::FedBy => "fed_by",
            Relation::Feeds => "feeds",
            Relation::LinksTo => "links_to",
            Relation::LinkedFrom => "linked_from",
        }
    }
}

impl Entry for RelatedItem {
    fn json(&self) -> Value {
        let short_ref = match &self.pointer.locator {
            Locator::Issue { id } => Some(id.short_ref().to_string()),
            _ => None,
        };
        self.pointer.json_with(json!({
            "relation": self.relation.as_str(),
            "short_ref": short_ref,
            "number": self.number,
            "title": self.title,
            "status": self.status,
            "doc_kind": self.doc_kind,
        }))
    }

    fn text(&self) -> String {
        let target = match &self.pointer.locator {
            Locator::Issue { id } => handle(self.number, id),
            other => other.text(),
        };
        let part = |before: &str, value: &Option<String>, after: &str| {
            value
                .as_ref()
                .map(|v| format!("{before}{v}{after}"))
                .unwrap_or_default()
        };
        let gone = match self.pointer.unreachable {
            Some(why) => format!(" — {}", why.as_str()),
            None => String::new(),
        };
        format!(
            "{:<11}  {target}{}{}{}{gone}",
            self.relation.as_str(),
            part(" — ", &self.title, ""),
            part(" — ", &self.status, ""),
            part(" (", &self.doc_kind, ")"),
        )
    }
}

impl CodeRootView {
    fn json(&self) -> Value {
        json!({ "id": self.id, "repo": self.repo, "state": self.state.as_str() })
    }

    fn text(&self) -> String {
        let repo = self
            .repo
            .as_ref()
            .map(|r| format!(" ({r})"))
            .unwrap_or_default();
        format!("root {}{repo}: {}", self.id, self.state.as_str())
    }
}

impl CodeRootState {
    fn as_str(self) -> &'static str {
        match self {
            CodeRootState::Indexed => "indexed",
            CodeRootState::NotIndexed => "not_indexed",
            CodeRootState::Confined => "confined",
        }
    }
}

impl Entry for CodeItem {
    fn json(&self) -> Value {
        match self {
            CodeItem::Pinned {
                targets,
                targets_omitted,
                never,
                why,
                map,
                task,
                health,
                source,
            } => json!({
                "basis": "pinned",
                "locators": targets.iter().map(|t| t.json_with(json!({}))).collect::<Vec<_>>(),
                "locators_omitted": targets_omitted,
                "never": never,
                "why": why,
                "map": map,
                "task": task,
                "health": health,
                "source": source.json(),
                "terms": null,
                "users": null,
                "generated": null,
            }),
            CodeItem::TitleMatch {
                target,
                terms,
                users,
                generated,
            } => json!({
                "basis": "title_match",
                "locators": [target.json_with(json!({}))],
                "locators_omitted": 0,
                "never": null,
                "why": null,
                "map": null,
                "task": null,
                "health": null,
                "source": null,
                "terms": terms,
                "users": users,
                "generated": generated,
            }),
        }
    }

    fn text(&self) -> String {
        match self {
            CodeItem::Pinned {
                targets,
                targets_omitted,
                never,
                why,
                map,
                task,
                health,
                source,
            } => {
                let places: Vec<String> = targets.iter().map(Pointer::text).collect();
                let never = match never.as_slice() {
                    [] => String::new(),
                    paths => format!(" — never {}", paths.join(", ")),
                };
                let why = why.as_ref().map(|w| format!(" — why: {w}"));
                format!(
                    "{task}: {}{}{never}{} — map {map}, {health}, in {}",
                    places.join(", "),
                    and_more(*targets_omitted),
                    why.unwrap_or_default(),
                    source.text()
                )
            }
            CodeItem::TitleMatch { target, users, .. } => {
                let defines = match &target.locator {
                    Locator::Code {
                        symbol: Some(name), ..
                    } => format!("defines {name}; "),
                    _ => String::new(),
                };
                format!("{} ({defines}{users} users)", target.locator.text())
            }
        }
    }
}
