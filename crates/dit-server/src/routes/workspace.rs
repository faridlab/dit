//! The workspace as a whole: status, schema, settings, Markdown rendering and the live-update
//! socket.

use std::sync::Arc;

use axum::extract::{State, WebSocketUpgrade};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use tokio::sync::broadcast;

use super::{read_dit, write_dit};
use crate::dto;
use crate::dto::{RenderInputDto, RenderOutputDto, SchemaDto, SettingsDto, StatusInfo};
use crate::error::{ApiError, ServerError};
use crate::state::AppState;

pub(super) fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/status", get(get_status))
        .route("/api/schema", get(get_schema))
        .route("/api/settings", get(get_settings).put(put_settings))
        // Pictures beside the page or issue that shows them (ADR 0026). An
        // upload is one commit; the body limit sits just above the 1 MB
        // cap so an oversize upload gets the facade's own sentence.
        .route("/api/markdown/render", post(render_markdown))
        .route("/api/events", get(events))
}

async fn get_status(
    State(state): State<Arc<AppState>>,
    who: crate::team::Who,
) -> Result<Json<StatusInfo>, ApiError> {
    let me = who.alias.clone();
    let info = read_dit(&state, move |dit| {
        let repo = dit.status();
        Ok(StatusInfo {
            ok: true,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            repo: dit.root().display().to_string(),
            branch: repo.branch,
            head: (!repo.head.is_empty()).then_some(repo.head),
            dirty: repo.dirty,
            me: (!me.is_empty()).then_some(me),
            mode: if dit.code_only() { "code" } else { "workspace" }.to_owned(),
            unreadable: dit
                .unreadable_files()
                .unwrap_or_default()
                .into_iter()
                .map(|f| dto::UnreadableFileDto {
                    path: f.path,
                    reason: f.reason,
                })
                .collect(),
        })
    })
    .await?;
    Ok(Json(info))
}

async fn get_schema(State(state): State<Arc<AppState>>) -> Result<Json<SchemaDto>, ApiError> {
    let schema = read_dit(&state, move |dit| Ok(dto::schema_dto(dit.workflow()))).await?;
    Ok(Json(schema))
}

async fn get_settings(
    State(state): State<Arc<AppState>>,
    who: crate::team::Who,
) -> Result<Json<SettingsDto>, ApiError> {
    let me = who.alias.clone();
    let settings = read_dit(&state, move |dit| Ok(dto::settings_dto(dit, &me))).await?;
    Ok(Json(settings))
}

/// Change the alias, layout and/or numbering. Every value is validated
/// before anything is written; the alias applies first (a clone-local git
/// config write, no commit), then numbering (a config-only commit), then the
/// layout migration — which moves files and rebuilds the index, and may
/// refuse (dirty tree) after the earlier changes already landed. The panel
/// sends one field at a time, and a refusal carries its own way out.
async fn put_settings(
    State(state): State<Arc<AppState>>,
    who: crate::team::Who,
    Json(input): Json<dto::SetSettingsDto>,
) -> Result<Json<SettingsDto>, ApiError> {
    let me = match &input.me {
        Some(text) => {
            let alias = text.trim();
            if alias.is_empty() {
                return Err(ServerError::BadRequest("an alias is required".into()).into());
            }
            if !alias
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            {
                return Err(ServerError::BadRequest(format!(
                    "`{alias}` cannot be an alias — use lowercase letters, digits and dashes"
                ))
                .into());
            }
            Some(alias.to_owned())
        }
        None => None,
    };
    let layout = match &input.layout {
        Some(text) => Some(
            dto::parse_layout(text)
                .ok_or_else(|| format!("`{text}` is not a layout (root or dotdir)"))
                .map_err(ServerError::BadRequest)?,
        ),
        None => None,
    };
    let numbering = match &input.numbering {
        Some(text) => Some(
            dto::parse_numbering(text)
                .ok_or_else(|| format!("`{text}` is not a numbering policy (local or on-merge)"))
                .map_err(ServerError::BadRequest)?,
        ),
        None => None,
    };
    // On a team server the alias is the person's account: a page cannot
    // rename who is writing.
    if who.team && me.is_some() {
        return Err(ServerError::Forbidden(
            "on a team server your alias is your account — an admin changes people".into(),
        )
        .into());
    }
    let announce_state = state.clone();
    let current_me = who.alias.clone();
    // On this machine a settings commit is the machine's own, as from the
    // CLI; on a team server it is the admin's who made it.
    let credit = if who.team { who.alias } else { String::new() };
    let settings = write_dit(&state, move |dit| {
        let me = match me {
            Some(alias) => {
                // Persist first, then switch what the handlers read: a
                // failed persist must not leave the process attributing
                // writes to a name the clone never saved.
                dit.set_me(&alias)?;
                announce_state.set_me(&alias);
                alias
            }
            None => current_me,
        };
        if let Some(n) = numbering {
            dit.set_numbering(n, &credit)?;
        }
        if let Some(l) = layout {
            dit.migrate_layout(l, &credit)?;
        }
        Ok(dto::settings_dto(dit, &me))
    })
    .await?;
    Ok(Json(settings))
}

async fn render_markdown(
    Json(input): Json<RenderInputDto>,
) -> Result<Json<RenderOutputDto>, ApiError> {
    // Rendering touches no workspace state — the same pure function the
    // stored views use, run on whatever the editor is typing.
    Ok(Json(RenderOutputDto {
        html: dit_core::render_markdown(&input.text),
    }))
}

async fn events(State(state): State<Arc<AppState>>, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |socket| async move {
        let mut rx = state.subscribe();
        let (mut sender, mut receiver) = socket.split();
        loop {
            tokio::select! {
                frame = rx.recv() => match frame {
                    Ok(frame) => {
                        if sender.send(axum::extract::ws::Message::Text(frame.into())).await.is_err() {
                            break;
                        }
                    }
                    // The client fell behind between writes; the next frame
                    // will trigger its refetch anyway, so lag is survivable.
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                },
                // Clients only send close frames and pings (answered by the
                // runtime); anything else is noise to ignore, and a closed
                // socket is the loop's exit.
                msg = receiver.next() => match msg {
                    Some(Ok(_)) => continue,
                    _ => break,
                },
            }
        }
    })
}
