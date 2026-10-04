//! The flows (ADR 0019): the list and one diagram.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};

use super::read_dit;
use crate::dto;
use crate::error::{ApiError, ServerError};
use crate::state::AppState;

pub(super) fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/flow", get(list_flows))
        .route("/api/flow/{name}", get(get_flow))
}

/// Every flow in the workspace with its member count (ADR 0019).
async fn list_flows(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<dto::FlowSummaryDto>>, ApiError> {
    let flows = read_dit(&state, move |dit| {
        let flows = dit.flows().map_err(ServerError::Dit)?;
        Ok(flows.iter().map(dto::flow_summary_dto).collect())
    })
    .await?;
    Ok(Json(flows))
}

async fn get_flow(
    State(state): State<Arc<AppState>>,
    Path(name): Path<String>,
) -> Result<Json<dto::FlowBoardDto>, ApiError> {
    let want = if name == "__all__" { None } else { Some(name) };
    let board = read_dit(&state, move |dit| {
        let board = dit.flow_board(want.as_deref()).map_err(ServerError::Dit)?;
        Ok(dto::flow_board_dto(&board))
    })
    .await?;
    Ok(Json(board))
}
