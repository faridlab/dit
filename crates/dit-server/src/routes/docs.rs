//! Doc pages (ADR 0010), document templates (ADR 0031) and image attachments (ADR 0026).

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;

use super::{read_dit, write_dit};
use crate::dto;
use crate::dto::{DocBodyDto, DocEntryDto};
use crate::error::{ApiError, ServerError};
use crate::routes::issues::resolve;
use crate::state::AppState;

pub(super) fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/attachments",
            post(post_attachment).layer(axum::extract::DefaultBodyLimit::max(
                dit_core::MAX_ATTACHMENT_BYTES + 64 * 1024,
            )),
        )
        .route("/api/attachments/{*path}", get(get_attachment))
        .route("/api/docs", get(list_docs))
        .route("/api/docs/move", post(move_doc))
        .route("/api/docs/templates", get(list_doc_templates))
        .route("/api/docs/from-template", post(doc_from_template))
        .route(
            "/api/docs/{*path}",
            get(get_doc).put(put_doc).delete(delete_doc),
        )
}

async fn list_docs(State(state): State<Arc<AppState>>) -> Result<Json<Vec<DocEntryDto>>, ApiError> {
    let entries = read_dit(&state, move |dit| {
        Ok(dit.list_docs().iter().map(dto::doc_entry_dto).collect())
    })
    .await?;
    Ok(Json(entries))
}

/// One picture's bytes, with the type its bytes say it is (never the type
/// its name claims) and `nosniff` from the security layer.
async fn get_attachment(
    State(state): State<Arc<AppState>>,
    Path(path): Path<String>,
) -> Result<Response, ApiError> {
    let found = read_dit(&state, move |dit| {
        dit.read_attachment(&path).map_err(ServerError::Dit)
    })
    .await?;
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, found.kind.mime()),
            (axum::http::header::CACHE_CONTROL, "private, max-age=3600"),
            (axum::http::header::CONTENT_DISPOSITION, "inline"),
        ],
        found.bytes,
    )
        .into_response())
}

#[derive(Deserialize)]
struct AttachParams {
    /// The page the picture belongs to (`docs/guide.md`)…
    doc: Option<String>,
    /// …or the issue whose body shows it…
    issue: Option<String>,
    /// …or the issue one of whose comments shows it.
    comment: Option<String>,
    /// The uploaded file's own name; only its words are kept.
    #[serde(default)]
    name: String,
}

/// Commit a picture beside its page or issue (ADR 0026) and answer with the
/// relative link to put in the markdown.
async fn post_attachment(
    State(state): State<Arc<AppState>>,
    who: crate::team::Who,
    Query(params): Query<AttachParams>,
    body: axum::body::Bytes,
) -> Result<Json<dto::AttachedDto>, ApiError> {
    let me = who.alias.clone();
    let attached = write_dit(&state, move |dit| {
        let target = match (params.doc, params.issue, params.comment) {
            (Some(doc), None, None) => dit_core::AttachTarget::Doc(doc),
            (None, Some(issue), None) => {
                dit_core::AttachTarget::Issue(resolve(dit, &issue)?.issue.id)
            }
            (None, None, Some(issue)) => {
                dit_core::AttachTarget::Comment(resolve(dit, &issue)?.issue.id)
            }
            _ => {
                return Err(ServerError::BadRequest(
                    "name exactly one of `doc`, `issue` or `comment`".into(),
                ))
            }
        };
        let mut tx = dit.transaction(&me).map_err(ServerError::Dit)?;
        let attached = tx
            .add_attachment(&target, &params.name, &body)
            .map_err(ServerError::Dit)?;
        tx.commit(&format!("dit attach: {}", attached.path))
            .map_err(ServerError::Dit)?;
        Ok(dto::AttachedDto {
            path: attached.path,
            link: attached.link,
        })
    })
    .await?;
    Ok(Json(attached))
}

async fn get_doc(
    State(state): State<Arc<AppState>>,
    Path(path): Path<String>,
) -> Result<Json<DocBodyDto>, ApiError> {
    let page = read_dit(&state, move |dit| {
        dit.read_doc(&path)
            .map(|body| DocBodyDto { path, body })
            .map_err(ServerError::Dit)
    })
    .await?;
    Ok(Json(page))
}

/// Create or overwrite a page. One save is one commit, formatted by
/// `dit fmt` — the response carries the formatted body back so the editor
/// can show exactly what landed.
async fn put_doc(
    State(state): State<Arc<AppState>>,
    who: crate::team::Who,
    Path(path): Path<String>,
    Json(input): Json<dto::BodyDto>,
) -> Result<Json<DocBodyDto>, ApiError> {
    let me = who.alias.clone();
    let saved = write_dit(&state, move |dit| {
        let mut tx = dit.transaction(&me).map_err(ServerError::Dit)?;
        tx.write_doc(&path, &input.body).map_err(ServerError::Dit)?;
        tx.commit(&format!("dit docs save: {path}"))
            .map_err(ServerError::Dit)?;
        dit.read_doc(&path)
            .map(|body| DocBodyDto { path, body })
            .map_err(ServerError::Dit)
    })
    .await?;
    Ok(Json(saved))
}

async fn delete_doc(
    State(state): State<Arc<AppState>>,
    who: crate::team::Who,
    Path(path): Path<String>,
) -> Result<StatusCode, ApiError> {
    let me = who.alias.clone();
    write_dit(&state, move |dit| {
        let mut tx = dit.transaction(&me).map_err(ServerError::Dit)?;
        tx.delete_doc(&path).map_err(ServerError::Dit)?;
        tx.commit(&format!("dit docs delete: {path}"))
            .map_err(ServerError::Dit)?;
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Move or rename a page. One transaction, one commit; identical bytes at
/// the new path plus removal of the old is what makes git record it as a
/// rename, keeping the page's history attached. A literal route, not under
/// the `{*path}` wildcard — and it can never shadow a real page, because a
/// `DocPath` must end in `.md`.
async fn move_doc(
    State(state): State<Arc<AppState>>,
    who: crate::team::Who,
    Json(input): Json<dto::MoveDocDto>,
) -> Result<StatusCode, ApiError> {
    let me = who.alias.clone();
    write_dit(&state, move |dit| {
        let mut tx = dit.transaction(&me).map_err(ServerError::Dit)?;
        tx.move_doc(&input.from, &input.to)
            .map_err(ServerError::Dit)?;
        // A self-move stages nothing; `commit` reports that as `None` and
        // it is still a success.
        tx.commit(&format!("dit docs move: {} -> {}", input.from, input.to))
            .map_err(ServerError::Dit)?;
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_doc_templates(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<dto::DocTemplateDto>>, ApiError> {
    let templates = read_dit(&state, |dit| {
        dit.doc_templates()
            .map(|all| all.into_iter().map(dto::DocTemplateDto::from).collect())
            .map_err(ServerError::Dit)
    })
    .await?;
    Ok(Json(templates))
}

/// Make a page from a template (ADR 0031) and answer it as written.
async fn doc_from_template(
    State(state): State<Arc<AppState>>,
    who: crate::team::Who,
    Json(input): Json<dto::NewDocFromTemplateDto>,
) -> Result<(StatusCode, Json<DocBodyDto>), ApiError> {
    let me = who.alias.clone();
    let page = write_dit(&state, move |dit| {
        let mut tx = dit.transaction(&me).map_err(ServerError::Dit)?;
        let path = tx
            .write_doc_from_template(&input.kind, &input.title)
            .map_err(ServerError::Dit)?;
        tx.commit(&format!("dit docs new: {path}"))
            .map_err(ServerError::Dit)?;
        let body = dit.read_doc(&path).map_err(ServerError::Dit)?;
        Ok(DocBodyDto { path, body })
    })
    .await?;
    Ok((StatusCode::CREATED, Json(page)))
}
