//! Release plans (DESIGN.md §15.2, ADR 0014).

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};

use super::{read_dit, write_dit};
use crate::dto;
use crate::dto::ReleaseDto;
use crate::error::{ApiError, ServerError};
use crate::state::AppState;

pub(super) fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/releases", get(list_releases))
        .route(
            "/api/releases/{version}",
            axum::routing::patch(patch_release),
        )
}

/// Every release plan, in roadmap order: dated ones first by target date,
/// then the undated by version.
async fn list_releases(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<ReleaseDto>>, ApiError> {
    let list = read_dit(&state, move |dit| {
        let hits = dit.releases().map_err(ServerError::Dit)?;
        Ok(hits.iter().map(dto::release_dto).collect())
    })
    .await?;
    Ok(Json(list))
}

/// Change a plan's status and/or target date. One commit, attributed to
/// the person who clicked — the same shape as an issue patch. There is no
/// create route: a plan is written by `dit release plan` (v0.9) or by hand.
async fn patch_release(
    State(state): State<Arc<AppState>>,
    who: crate::team::Who,
    Path(version): Path<String>,
    Json(input): Json<dto::ReleasePatchDto>,
) -> Result<Json<ReleaseDto>, ApiError> {
    // A version that could not be a folder name is a malformed request,
    // not a lookup — refused before the workspace is ever asked.
    dit_core::validate_release_version(&version)
        .map_err(|e| ServerError::BadRequest(e.to_string()))?;
    let patch = dto::to_release_patch(input).map_err(ServerError::BadRequest)?;
    let me = who.alias.clone();
    let release = write_dit(&state, move |dit| {
        let mut tx = dit.transaction(&me).map_err(ServerError::Dit)?;
        tx.set_release(&version, patch).map_err(ServerError::Dit)?;
        tx.commit(&format!("release {version}: update plan"))
            .map_err(ServerError::Dit)?;
        let stored = dit
            .release(&version)
            .map_err(ServerError::Dit)?
            .ok_or_else(|| ServerError::Internal("release vanished after commit".to_owned()))?;
        Ok(dto::release_dto(&stored))
    })
    .await?;
    Ok(Json(release))
}
