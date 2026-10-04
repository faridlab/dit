//! Issues, comments, history, claims and the board on the wire — and the field patches the browser
//! sends, with the three-state clear semantics.

use dit_core::{
    render_markdown, ClearableField, Comment, FieldPatch, IndexedIssue, IssueKind, Priority,
    StoredFieldEvent, WorkspaceComment,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::double_option;

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct IssueListDto {
    pub total: usize,
    pub items: Vec<IssueDto>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct IssueDto {
    pub id: String,
    pub short_ref: String,
    /// The human-friendly handle (ADR 0007): `Some(12)` displays as `#12`.
    /// Absent until assigned — never invented client-side.
    pub number: Option<u32>,
    pub title: String,
    #[serde(rename = "type")]
    #[ts(rename = "type")]
    pub kind: String,
    pub status: String,
    pub priority: Option<String>,
    pub reporter: Option<String>,
    pub assignees: Vec<String>,
    pub labels: Vec<String>,
    pub epic: Option<String>,
    pub estimate: Option<u32>,
    pub sprint: Option<String>,
    pub due: Option<String>,
    /// When the work is planned to begin, `YYYY-MM-DD`. Absent for most
    /// issues — the plan views infer a bar from `due` and the estimate
    /// rather than writing one back.
    pub start: Option<String>,
    /// Ids of the issues this one waits on, in the file's order. Empty when
    /// nothing blocks it — always present so the client never has to guess.
    pub blocked_by: Vec<String>,
    /// Non-gating relations (ADR 0020): what feeds this issue.
    pub fed_by: Vec<String>,
    /// The lane this issue belongs to (ADR 0015); absent = Unlaned.
    pub lane: Option<String>,
    /// The orchestrations this issue belongs to (ADR 0019), by name.
    pub flows: Vec<String>,
    /// Scenarios that must be proven for `env` before this is ready (ADR 0024).
    pub needs_scenarios: Vec<String>,
    /// Scenarios this issue delivers (ADR 0024).
    pub proves: Vec<String>,
    /// The environment this issue works against, by name (ADR 0024).
    pub env: Option<String>,
    /// Who claims exclusive intent (ADR 0015); absent = unclaimed. Liveness
    /// is derived client-side from `claimed_at` + the TTL in the schema.
    pub claimed_by: Option<String>,
    /// RFC3339, written by `claim` alongside `claimed_by`.
    pub claimed_at: Option<String>,
    pub created: String,
    pub updated: String,
    pub body: String,
    pub body_html: String,
    /// The issue's folder, relative to the content root
    /// (`issues/2026/10/<folder>`): what a relative link in its body or
    /// comments — an attachment (ADR 0026) — resolves against.
    pub dir: String,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct CommentDto {
    pub id: String,
    pub issue_id: String,
    pub author: String,
    pub created: String,
    /// The parent comment this replies to (§4.4); absent = top-level.
    pub reply_to: Option<String>,
    pub body: String,
    pub body_html: String,
}

/// One row of the workspace comment feed: a comment plus enough of its
/// issue to render it without a second request per row.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct WorkspaceCommentDto {
    pub id: String,
    pub issue_id: String,
    /// The issue's permanent handle, for opening it from the feed.
    pub short_ref: String,
    /// `Some(12)` displays as `#12`; absent until the issue is numbered.
    pub number: Option<u32>,
    /// Empty when the issue is no longer indexed.
    pub title: String,
    pub author: String,
    pub created: String,
    pub body: String,
    pub body_html: String,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct FieldEventDto {
    pub seq: i64,
    pub field: String,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub author: String,
    pub ts: String,
    pub commit_sha: String,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct BoardDto {
    pub columns: Vec<BoardColumnDto>,
}

/// Flat on purpose: the stray "not in workflow" column has no workflow
/// status behind it, so there is no `StatusDto` to nest — the client that
/// wants categories already fetched `/api/schema`.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct BoardColumnDto {
    pub id: String,
    pub label: String,
    pub wip_limit: Option<u32>,
    pub issues: Vec<BoardIssueDto>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct BoardIssueDto {
    pub id: String,
    pub short_ref: String,
    pub number: Option<u32>,
    pub title: String,
    pub priority: Option<String>,
    /// The free-form lane, for the board's lane filter (ADR 0019).
    pub lane: Option<String>,
    #[serde(rename = "type")]
    #[ts(rename = "type")]
    pub kind: String,
    pub assignees: Vec<String>,
    pub labels: Vec<String>,
    pub estimate: Option<u32>,
    pub updated: String,
}

/// The create request. Everything but the title is optional; the server
/// stamps reporter and timestamps.
#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct NewIssueDto {
    pub title: String,
    #[serde(rename = "type", default)]
    #[ts(rename = "type", optional)]
    pub kind: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub status: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub priority: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub assignees: Option<Vec<String>>,
    #[serde(default)]
    #[ts(optional)]
    pub labels: Option<Vec<String>>,
    #[serde(default)]
    #[ts(optional)]
    pub estimate: Option<u32>,
    /// The lane the issue is born into (ADR 0015); absent = Unlaned.
    #[serde(default)]
    #[ts(optional)]
    pub lane: Option<String>,
    /// The flows the issue is born into (ADR 0019).
    #[serde(default)]
    #[ts(optional)]
    pub flows: Option<Vec<String>>,
    #[serde(default)]
    pub body: String,
}

/// The patch request: `{ "set": { ...fields } }`. Absent fields are
/// untouched. The optional fields (`priority`, `epic`, `estimate`, `sprint`,
/// `due`, `start`) can also be cleared: send `null`, or `""` for the string
/// ones, and the key is removed from the file.
#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct SetIssueDto {
    pub set: FieldPatchDto,
    /// The `--force` escape (ADR 0015): write the status even when it is not
    /// one of the workflow's statuses. Absent = validated.
    #[serde(default)]
    pub force: bool,
}

/// One issue patch. Three states per optional field: key absent — untouched;
/// `null` (or `""` for strings) — cleared, the key leaves the file; a value —
/// set. Required fields (`title`, `type`, `status`) only take values, and the
/// list fields clear by being set to `[]`.
#[derive(Debug, Deserialize, Default, TS)]
#[ts(export)]
pub struct FieldPatchDto {
    #[serde(default)]
    #[ts(optional)]
    pub title: Option<String>,
    #[serde(rename = "type", default)]
    #[ts(rename = "type", optional)]
    pub kind: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub status: Option<String>,
    /// `p0`..`p4`; `null` or `""` clears.
    #[serde(default, deserialize_with = "double_option")]
    #[ts(optional)]
    pub priority: Option<Option<String>>,
    #[serde(default)]
    #[ts(optional)]
    pub assignees: Option<Vec<String>>,
    #[serde(default)]
    #[ts(optional)]
    pub labels: Option<Vec<String>>,
    #[serde(default)]
    #[ts(optional)]
    pub reporter: Option<String>,
    /// The full 26-character id of the parent epic; `null` or `""` clears.
    #[serde(default, deserialize_with = "double_option")]
    #[ts(optional)]
    pub epic: Option<Option<String>>,
    /// `null` clears.
    #[serde(default, deserialize_with = "double_option")]
    #[ts(optional)]
    pub estimate: Option<Option<u32>>,
    /// `null` or `""` clears.
    #[serde(default, deserialize_with = "double_option")]
    #[ts(optional)]
    pub sprint: Option<Option<String>>,
    /// `YYYY-MM-DD`; `null` or `""` clears.
    #[serde(default, deserialize_with = "double_option")]
    #[ts(optional)]
    pub due: Option<Option<String>>,
    /// `YYYY-MM-DD`; `null` or `""` clears.
    #[serde(default, deserialize_with = "double_option")]
    #[ts(optional)]
    pub start: Option<Option<String>>,
    /// Replaces the whole list, like `assignees` and `labels`. Each entry is
    /// a full 26-character issue id.
    #[serde(default)]
    #[ts(optional)]
    pub blocked_by: Option<Vec<String>>,
    /// The non-gating relation (ADR 0020). Replaces the whole list.
    #[serde(default)]
    #[ts(optional)]
    pub fed_by: Option<Vec<String>>,
    /// The lane id (ADR 0015); `null` or `""` clears back to Unlaned.
    #[serde(default, deserialize_with = "double_option")]
    #[ts(optional)]
    pub lane: Option<Option<String>>,
    /// Replaces the whole membership set, like `labels` (ADR 0019).
    #[serde(default)]
    #[ts(optional)]
    pub flows: Option<Vec<String>>,
    /// Replaces the set of scenarios this issue needs proven (ADR 0024).
    #[serde(default)]
    #[ts(optional)]
    pub needs_scenarios: Option<Vec<String>>,
    /// Replaces the set of scenarios this issue proves (ADR 0024).
    #[serde(default)]
    #[ts(optional)]
    pub proves: Option<Vec<String>>,
    /// The environment name; `null` or `""` clears it.
    #[serde(default, deserialize_with = "double_option")]
    #[ts(optional)]
    pub env: Option<Option<String>>,
}

/// The claim request (ADR 0015): `{"action":"claim"}` plus the escape
/// hatches. `action` defaults to `claim`.
#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct ClaimRequestDto {
    /// `claim` | `renew` | `takeover` | `release`.
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub force: bool,
}

/// What `claim` did — `wrote: false` means no commit was needed.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ClaimReportDto {
    pub wrote: bool,
    pub note: String,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct BodyDto {
    pub body: String,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct CommentInputDto {
    pub body: String,
    /// The parent comment this replies to (§4.4): its id or 7-char short
    /// form, resolved among this issue's comments. Absent = top-level.
    #[serde(default)]
    #[ts(optional)]
    pub reply_to: Option<String>,
}

pub fn kind_str(kind: IssueKind) -> String {
    kind.as_str().to_owned()
}

pub fn priority_str(p: Priority) -> String {
    p.as_str().to_owned()
}

/// `"p1"` → `Priority::P1`, used by the patch and create endpoints.
pub fn parse_priority(text: &str) -> Option<Priority> {
    match text {
        "p0" => Some(Priority::P0),
        "p1" => Some(Priority::P1),
        "p2" => Some(Priority::P2),
        "p3" => Some(Priority::P3),
        "p4" => Some(Priority::P4),
        _ => None,
    }
}

pub fn parse_kind(text: &str) -> Option<IssueKind> {
    match text {
        "task" => Some(IssueKind::Task),
        "bug" => Some(IssueKind::Bug),
        "story" => Some(IssueKind::Story),
        "spike" => Some(IssueKind::Spike),
        "chore" => Some(IssueKind::Chore),
        _ => None,
    }
}

pub fn issue_dto(hit: &IndexedIssue) -> IssueDto {
    let issue = &hit.issue;
    IssueDto {
        id: issue.id.as_str().to_owned(),
        short_ref: issue.id.short_ref().as_str().to_owned(),
        number: issue.number,
        title: issue.title.clone(),
        kind: kind_str(issue.kind),
        status: issue.status.clone(),
        priority: issue.priority.map(priority_str),
        reporter: issue.reporter.clone(),
        assignees: issue.assignees.clone(),
        labels: issue.labels.clone(),
        epic: issue.epic.as_ref().map(|e| e.as_str().to_owned()),
        estimate: issue.estimate,
        sprint: issue.sprint.clone(),
        due: issue.due.clone(),
        start: issue.start.clone(),
        blocked_by: issue
            .blocked_by
            .iter()
            .map(|b| b.as_str().to_owned())
            .collect(),
        fed_by: issue.fed_by.iter().map(|b| b.as_str().to_owned()).collect(),
        lane: issue.lane.clone(),
        flows: issue.flows.clone(),
        needs_scenarios: issue.needs_scenarios.clone(),
        proves: issue.proves.clone(),
        env: issue.env.clone(),
        claimed_by: issue.claimed_by.clone(),
        claimed_at: issue.claimed_at.clone(),
        created: issue.created.clone(),
        updated: issue.updated.clone(),
        body: issue.body.clone(),
        body_html: render_markdown(&issue.body),
        dir: issue_dir(&hit.path),
    }
}

pub fn indexed_dto(hit: &IndexedIssue) -> IssueDto {
    issue_dto(hit)
}

/// The folder of an issue body's repo path, relative to the content root.
/// Only the `.dit/` layout puts content below a prefix (ADR 0005), and in the
/// root layout no issue path starts with `.dit/`.
fn issue_dir(path: &str) -> String {
    let below = path.strip_prefix(".dit/").unwrap_or(path);
    below.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned()
}

pub fn comment_dto(issue_id: &dit_core::IssueId, comment: &Comment) -> CommentDto {
    CommentDto {
        id: comment.id.as_str().to_owned(),
        issue_id: issue_id.as_str().to_owned(),
        author: comment.author.clone(),
        created: comment.created.clone(),
        reply_to: comment.reply_to.as_ref().map(|r| r.as_str().to_owned()),
        body: comment.body.clone(),
        body_html: render_markdown(&comment.body),
    }
}

pub fn workspace_comment_dto(row: &WorkspaceComment) -> WorkspaceCommentDto {
    WorkspaceCommentDto {
        id: row.comment.id.as_str().to_owned(),
        issue_id: row.issue_id.as_str().to_owned(),
        short_ref: row.issue_id.short_ref().as_str().to_owned(),
        number: row.number,
        title: row.title.clone(),
        author: row.comment.author.clone(),
        created: row.comment.created.clone(),
        body: row.comment.body.clone(),
        body_html: render_markdown(&row.comment.body),
    }
}

pub fn field_event_dto(e: &StoredFieldEvent) -> FieldEventDto {
    FieldEventDto {
        seq: e.seq,
        field: e.field.clone(),
        old_value: e.old_value.clone(),
        new_value: e.new_value.clone(),
        author: e.author.clone(),
        ts: e.ts.clone(),
        commit_sha: e.commit_sha.clone(),
    }
}

/// Fold the wire's three states into the domain's two: a value to set, or a
/// note in `clear`. `""` counts as clear for string fields so a form that
/// empties a text box does the obvious thing.
fn tri_state<'a, T>(
    field: ClearableField,
    value: &'a Option<Option<T>>,
    is_blank: impl Fn(&T) -> bool,
    clear: &mut Vec<ClearableField>,
) -> Option<&'a T> {
    match value {
        None => None,
        Some(None) => {
            clear.push(field);
            None
        }
        Some(Some(v)) if is_blank(v) => {
            clear.push(field);
            None
        }
        Some(Some(v)) => Some(v),
    }
}

/// Wire patch → domain patch. Enum names are validated here so the error a
/// user sees names the field, not a parser stack.
pub fn to_field_patch(dto: FieldPatchDto) -> Result<FieldPatch, String> {
    let kind = match &dto.kind {
        Some(text) => Some(parse_kind(text).ok_or_else(|| format!("`{text}` is not a type"))?),
        None => None,
    };
    let mut clear = Vec::new();
    let blank = |s: &String| s.trim().is_empty();
    let never = |_: &u32| false;
    let priority = match tri_state(ClearableField::Priority, &dto.priority, blank, &mut clear) {
        Some(text) => {
            Some(parse_priority(text).ok_or_else(|| format!("`{text}` is not a priority"))?)
        }
        None => None,
    };
    let epic = match tri_state(ClearableField::Epic, &dto.epic, blank, &mut clear) {
        Some(text) => Some(
            dit_core::IssueId::parse(text)
                .map_err(|e| format!("`{text}` is not an issue id: {e}"))?,
        ),
        None => None,
    };
    let estimate = tri_state(ClearableField::Estimate, &dto.estimate, never, &mut clear).copied();
    let sprint = tri_state(ClearableField::Sprint, &dto.sprint, blank, &mut clear).cloned();
    let due = tri_state(ClearableField::Due, &dto.due, blank, &mut clear).cloned();
    let start = tri_state(ClearableField::Start, &dto.start, blank, &mut clear).cloned();
    let lane = tri_state(ClearableField::Lane, &dto.lane, blank, &mut clear).cloned();
    let flows = dto.flows.clone();
    let env = tri_state(ClearableField::Env, &dto.env, blank, &mut clear).cloned();
    let ids = |field: &Option<Vec<String>>| -> Result<Option<Vec<dit_core::IssueId>>, String> {
        match field {
            Some(ids) => Ok(Some(
                ids.iter()
                    .map(|text| {
                        dit_core::IssueId::parse(text)
                            .map_err(|e| format!("`{text}` is not an issue id: {e}"))
                    })
                    .collect::<Result<Vec<_>, _>>()?,
            )),
            None => Ok(None),
        }
    };
    let blocked_by = ids(&dto.blocked_by)?;
    let fed_by = ids(&dto.fed_by)?;
    Ok(FieldPatch {
        title: dto.title,
        kind,
        status: dto.status,
        priority,
        // Number stays facade-owned (ADR 0007): the API offers no renumber
        // hatch — repairs go through the CLI's field edit, deliberately.
        number: None,
        assignees: dto.assignees,
        labels: dto.labels,
        reporter: dto.reporter,
        epic,
        estimate,
        sprint,
        due,
        start,
        blocked_by,
        fed_by,
        lane,
        flows,
        needs_scenarios: dto.needs_scenarios,
        proves: dto.proves,
        env,
        // Claims are `POST /api/issues/{id}/claim`'s to write (ADR 0015) —
        // never a generic field edit.
        claimed_by: None,
        claimed_at: None,
        clear,
    })
}
