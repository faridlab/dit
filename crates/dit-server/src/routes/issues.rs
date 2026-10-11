//! Issues, their comments, history and claims, and the board.

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use dit_core::Dit;
use serde::Deserialize;

use super::{read_dit, write_dit};
use crate::dto;
use crate::dto::{
    BoardColumnDto, BoardDto, BoardIssueDto, CommentDto, FieldEventDto, IssueDto, IssueListDto,
    WorkspaceCommentDto,
};
use crate::error::{ApiError, CResult, ServerError};
use crate::state::AppState;

pub(super) fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/issues", get(list_issues).post(create_issue))
        .route(
            "/api/issues/{id}",
            get(get_issue).patch(patch_issue).delete(delete_issue),
        )
        .route("/api/issues/{id}/body", put(put_body))
        .route(
            "/api/issues/{id}/comments",
            get(list_comments).post(post_comment),
        )
        .route("/api/issues/{id}/history", get(get_history))
        // Relations both ways and the neighbourhood around the issue (ADR 0033).
        .route("/api/issues/{id}/related", get(get_related))
        .route("/api/issues/{id}/claim", post(post_claim))
        .route("/api/comments", get(list_recent_comments))
        .route("/api/board", get(get_board))
}

#[derive(Deserialize)]
struct ListParams {
    /// A DQL expression; empty means every issue.
    q: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
}

async fn list_issues(
    State(state): State<Arc<AppState>>,
    who: crate::team::Who,
    Query(params): Query<ListParams>,
) -> Result<Json<IssueListDto>, ApiError> {
    let q = params.q.unwrap_or_default();
    let limit = params.limit.unwrap_or(100).clamp(1, 500);
    let offset = params.offset.unwrap_or(0);
    let me = who.alias.clone();
    // The total is every match, not the page: a client counting the
    // workspace from it would otherwise stop at the first page.
    let page = read_dit(&state, move |dit| {
        dit.query_page(&q, (!me.is_empty()).then_some(me.as_str()), offset, limit)
            .map_err(ServerError::Dit)
    })
    .await?;
    let total = page.total;
    let items = page.issues.iter().map(dto::indexed_dto).collect();
    Ok(Json(IssueListDto { total, items }))
}

/// Resolve a path parameter against the workspace: full id, short ref or
/// `#N` — ambiguity-rejecting (ADR 0018), so a duplicate number can never
/// route an acting request to a silently chosen issue.
pub(crate) fn resolve(dit: &Dit, needle: &str) -> CResult<dit_core::IndexedIssue> {
    let id = dit.resolve(needle).map_err(ServerError::Dit)?;
    match dit.get(id.as_str()).map_err(ServerError::Dit)? {
        Some(hit) => Ok(hit),
        None => Err(ServerError::NotFound(format!(
            "no issue matches `{needle}`"
        ))),
    }
}

async fn get_issue(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<IssueDto>, ApiError> {
    let issue = read_dit(&state, move |dit| Ok(dto::issue_dto(&resolve(dit, &id)?))).await?;
    Ok(Json(issue))
}

async fn create_issue(
    State(state): State<Arc<AppState>>,
    who: crate::team::Who,
    Json(input): Json<dto::NewIssueDto>,
) -> Result<(StatusCode, Json<IssueDto>), ApiError> {
    let kind = match &input.kind {
        Some(text) => dto::parse_kind(text)
            .ok_or_else(|| format!("`{text}` is not a type"))
            .map_err(ServerError::BadRequest)?,
        None => dit_core::IssueKind::Task,
    };
    let priority = match &input.priority {
        Some(text) => Some(
            dto::parse_priority(text)
                .ok_or_else(|| format!("`{text}` is not a priority"))
                .map_err(ServerError::BadRequest)?,
        ),
        None => None,
    };
    let me = who.alias.clone();
    let title = input.title.clone();
    let issue = write_dit(&state, move |dit| {
        let draft = dit_core::IssueDraft {
            title: input.title,
            kind,
            status: input.status,
            priority,
            // The number is facade-owned (ADR 0007): `numbering: local`
            // assigns it in the transaction, and it is never client input.
            number: None,
            // The reporter is who clicked, not who the request claims —
            // identity is server-side state, not client input.
            reporter: (!me.is_empty()).then(|| me.clone()),
            // Absent on the wire means empty, the same default serde applies.
            assignees: input.assignees.unwrap_or_default(),
            labels: input.labels.unwrap_or_default(),
            epic: None,
            estimate: input.estimate,
            sprint: None,
            due: None,
            start: None,
            blocked_by: Vec::new(),
            fed_by: Vec::new(),
            lane: input.lane,
            flows: input.flows.unwrap_or_default(),
            body: input.body,
        };
        let mut tx = dit.transaction(&me).map_err(ServerError::Dit)?;
        let id = tx.create_issue(draft).map_err(ServerError::Dit)?;
        let short = id.short_ref().as_str().to_owned();
        tx.commit(&format!("create {short}: {title}"))
            .map_err(ServerError::Dit)?;
        let stored = resolve(dit, id.as_str())?;
        Ok(dto::issue_dto(&stored))
    })
    .await?;
    Ok((StatusCode::CREATED, Json(issue)))
}

async fn patch_issue(
    State(state): State<Arc<AppState>>,
    who: crate::team::Who,
    Path(id): Path<String>,
    Json(input): Json<dto::SetIssueDto>,
) -> Result<Json<IssueDto>, ApiError> {
    let patch = dto::to_field_patch(input.set).map_err(ServerError::BadRequest)?;
    let force = input.force;
    let me = who.alias.clone();
    let needle = id;
    let issue = write_dit(&state, move |dit| {
        let target = resolve(dit, &needle)?;
        let id = target.issue.id;
        let short = target.issue.id.short_ref().as_str().to_owned();
        let mut tx = dit.transaction(&me).map_err(ServerError::Dit)?;
        tx.set_fields_opts(&id, patch, force)
            .map_err(ServerError::Dit)?;
        tx.commit(&format!("update {short}"))
            .map_err(ServerError::Dit)?;
        let stored = resolve(dit, id.as_str())?;
        Ok(dto::issue_dto(&stored))
    })
    .await?;
    Ok(Json(issue))
}

/// Delete an issue and its comments in one commit. 204 with no body; the
/// issue's history stays readable through the activity feed, which already
/// tolerates a subject that no longer exists.
async fn delete_issue(
    State(state): State<Arc<AppState>>,
    who: crate::team::Who,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let me = who.alias.clone();
    let needle = id;
    write_dit(&state, move |dit| {
        let target = resolve(dit, &needle)?;
        let id = target.issue.id;
        let short = id.short_ref().as_str().to_owned();
        let mut tx = dit.transaction(&me).map_err(ServerError::Dit)?;
        tx.delete_issue(&id).map_err(ServerError::Dit)?;
        tx.commit(&format!("delete {short}: {}", target.issue.title))
            .map_err(ServerError::Dit)?;
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn put_body(
    State(state): State<Arc<AppState>>,
    who: crate::team::Who,
    Path(id): Path<String>,
    Json(input): Json<dto::BodyDto>,
) -> Result<Json<IssueDto>, ApiError> {
    let me = who.alias.clone();
    let needle = id;
    let issue = write_dit(&state, move |dit| {
        let target = resolve(dit, &needle)?;
        let id = target.issue.id;
        let short = target.issue.id.short_ref().as_str().to_owned();
        let mut tx = dit.transaction(&me).map_err(ServerError::Dit)?;
        tx.set_body(&id, &input.body).map_err(ServerError::Dit)?;
        tx.commit(&format!("update {short}: body"))
            .map_err(ServerError::Dit)?;
        let stored = resolve(dit, id.as_str())?;
        Ok(dto::issue_dto(&stored))
    })
    .await?;
    Ok(Json(issue))
}

async fn list_comments(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<Vec<CommentDto>>, ApiError> {
    let needle = id;
    let comments = read_dit(&state, move |dit| {
        let target = resolve(dit, &needle)?;
        let list = dit.comments(&target.issue.id).map_err(ServerError::Dit)?;
        Ok(list
            .iter()
            .map(|c| dto::comment_dto(&target.issue.id, c))
            .collect())
    })
    .await?;
    Ok(Json(comments))
}

async fn post_comment(
    State(state): State<Arc<AppState>>,
    who: crate::team::Who,
    Path(id): Path<String>,
    Json(input): Json<dto::CommentInputDto>,
) -> Result<(StatusCode, Json<CommentDto>), ApiError> {
    let me = who.alias.clone();
    let needle = id;
    let comment = write_dit(&state, move |dit| {
        let target = resolve(dit, &needle)?;
        let issue_id = target.issue.id;
        let short = target.issue.id.short_ref().as_str().to_owned();
        // A reply must name a comment on this very issue — the thread lives
        // on the issue under discussion, nowhere else (§4.4).
        let parent = match &input.reply_to {
            Some(needle) => {
                let comments = dit.comments(&issue_id).map_err(ServerError::Dit)?;
                let hits: Vec<_> = comments
                    .iter()
                    .filter(|c| {
                        c.id.as_str() == needle || c.id.as_str().starts_with(needle.as_str())
                    })
                    .collect();
                match hits.as_slice() {
                    [one] => Some(one.id),
                    [] => {
                        return Err(ServerError::BadRequest(format!(
                            "no comment on this issue matches `{needle}`"
                        )))?;
                    }
                    many => {
                        return Err(ServerError::BadRequest(format!(
                            "`{needle}` matches {} comments — use more of the id",
                            many.len()
                        )))?;
                    }
                }
            }
            None => None,
        };
        let mut tx = dit.transaction(&me).map_err(ServerError::Dit)?;
        tx.comment(&issue_id, &me, parent.as_ref(), &input.body)
            .map_err(ServerError::Dit)?;
        tx.commit(&format!("comment on {short}"))
            .map_err(ServerError::Dit)?;
        // The stored comment carries the id and timestamp; the transaction
        // mints both, so read back rather than guess.
        let stored = dit
            .comments(&issue_id)
            .map_err(ServerError::Dit)?
            .pop()
            .ok_or_else(|| ServerError::Internal("comment vanished after commit".to_owned()))?;
        Ok(dto::comment_dto(&issue_id, &stored))
    })
    .await?;
    Ok((StatusCode::CREATED, Json(comment)))
}

#[derive(Deserialize)]
struct RecentCommentsParams {
    limit: Option<usize>,
}

/// The newest comments across every issue — the timeline's other half.
async fn list_recent_comments(
    State(state): State<Arc<AppState>>,
    Query(params): Query<RecentCommentsParams>,
) -> Result<Json<Vec<WorkspaceCommentDto>>, ApiError> {
    let limit = params.limit.unwrap_or(100).clamp(1, 500);
    let rows = read_dit(&state, move |dit| {
        let list = dit.recent_comments(limit).map_err(ServerError::Dit)?;
        Ok(list.iter().map(dto::workspace_comment_dto).collect())
    })
    .await?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
struct HistoryParams {
    field: Option<String>,
}

async fn get_history(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(params): Query<HistoryParams>,
) -> Result<Json<Vec<FieldEventDto>>, ApiError> {
    let needle = id;
    let field = params.field;
    let events = read_dit(&state, move |dit| {
        let target = resolve(dit, &needle)?;
        let list = dit
            .history(&target.issue.id, field.as_deref())
            .map_err(ServerError::Dit)?;
        Ok(list.iter().map(dto::field_event_dto).collect())
    })
    .await?;
    Ok(Json(events))
}

#[derive(Deserialize)]
struct RelatedParams {
    depth: Option<usize>,
}

/// One issue's relations both ways and the graph around it, out to
/// `depth` hops (1 by default, at most 3).
async fn get_related(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(params): Query<RelatedParams>,
) -> Result<Json<dto::IssueRelatedDto>, ApiError> {
    let needle = id;
    let depth = params.depth.unwrap_or(1);
    let related = read_dit(&state, move |dit| {
        let target = resolve(dit, &needle)?;
        let id = target.issue.id;
        let relations = dit.relations(&id).map_err(ServerError::Dit)?;
        let around = dit.related(&id, depth).map_err(ServerError::Dit)?;
        Ok(dto::issue_related_dto(&relations, &around))
    })
    .await?;
    Ok(Json(related))
}

/// Claim, renew, take over or release (ADR 0015). The acting actor is the
/// server's alias — identity is server-side state, never client input.
async fn post_claim(
    State(state): State<Arc<AppState>>,
    who: crate::team::Who,
    Path(id): Path<String>,
    Json(input): Json<dto::ClaimRequestDto>,
) -> Result<Json<dto::ClaimReportDto>, ApiError> {
    let action = input.action.unwrap_or_else(|| "claim".into());
    let opts = match action.as_str() {
        "claim" => dit_core::ClaimOptions::default(),
        "renew" => dit_core::ClaimOptions {
            renew: true,
            ..Default::default()
        },
        "takeover" => dit_core::ClaimOptions {
            takeover: true,
            ..Default::default()
        },
        "release" => dit_core::ClaimOptions {
            release: true,
            ..Default::default()
        },
        other => {
            return Err(ApiError::bad_request(format!(
                "`{other}` is not a claim action (claim, renew, takeover, release)"
            )))?;
        }
    };
    let opts = dit_core::ClaimOptions {
        force: input.force,
        ..opts
    };
    let me = who.alias.clone();
    let needle = id;
    let report = write_dit(&state, move |dit| {
        let target = resolve(dit, &needle)?;
        let report = dit
            .claim(&target.issue.id, &me, opts)
            .map_err(ServerError::Dit)?;
        Ok(dto::ClaimReportDto {
            wrote: report.wrote,
            note: report.note,
        })
    })
    .await?;
    Ok(Json(report))
}

async fn get_board(State(state): State<Arc<AppState>>) -> Result<Json<BoardDto>, ApiError> {
    let board = read_dit(&state, move |dit| {
        let board = dit.board().map_err(ServerError::Dit)?;
        Ok(BoardDto {
            columns: board
                .columns
                .iter()
                .map(|col| BoardColumnDto {
                    id: col.status.clone(),
                    label: col.label.clone(),
                    wip_limit: col.wip_limit,
                    issues: col
                        .issues
                        .iter()
                        .map(|hit| BoardIssueDto {
                            id: hit.issue.id.as_str().to_owned(),
                            short_ref: hit.issue.id.short_ref().as_str().to_owned(),
                            number: hit.issue.number,
                            title: hit.issue.title.clone(),
                            priority: hit.issue.priority.map(dto::priority_str),
                            lane: hit.issue.lane.clone(),
                            kind: dto::kind_str(hit.issue.kind),
                            assignees: hit.issue.assignees.clone(),
                            labels: hit.issue.labels.clone(),
                            estimate: hit.issue.estimate,
                            updated: hit.issue.updated.clone(),
                        })
                        .collect(),
                })
                .collect(),
        })
    })
    .await?;
    Ok(Json(board))
}
