//! Morse (§20): the catalogue, runs and sends, environments, imports and the workbench's scenario
//! edits.

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;

use super::{read_dit, write_dit};
use crate::dto;
use crate::error::{ApiError, ServerError};
use crate::state::AppState;

pub(super) fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/morse", get(get_morse))
        // A run is a write: it sends, and it records what happened. It is
        // also the one place the browser reaches the network, and it can
        // only reach a host this machine already allows — the allowlist is
        // never editable from here (§20.5).
        .route("/api/morse/run/{scenario}", post(run_morse))
        // Send is the workbench's one-operation twin of Run (ADR 0023): the
        // same gates, and the page still cannot name a host or trust one.
        .route("/api/morse/send", post(send_morse))
        // Imports convert once and keep no address, credential or script
        // (ADR 0027). A collection can be large; the limit says how large.
        .route(
            "/api/morse/import/preview",
            post(preview_morse_import)
                .layer(axum::extract::DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route(
            "/api/morse/import",
            post(morse_import).layer(axum::extract::DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route("/api/morse/import/env", post(morse_import_env))
        // Registering a spec is a config commit (ADR 0027); the candidates
        // are committed files that read as OpenAPI.
        .route("/api/morse/specs", post(register_morse_spec))
        .route("/api/morse/specs/candidates", get(get_spec_candidates))
        .route(
            "/api/morse/specs/{id}",
            axum::routing::delete(unregister_morse_spec),
        )
        .route("/api/morse/envs", get(get_morse_envs))
        // Environments are edited here and trusted nowhere here (ADR 0027):
        // values go in and never come back, and the allowlist is not a field.
        .route(
            "/api/morse/envs/{name}",
            put(set_morse_env)
                .patch(edit_morse_env)
                .delete(delete_morse_env),
        )
        .route("/api/morse/runs", get(get_morse_runs))
        .route("/api/morse/scenarios", post(create_morse_scenario))
        // Rename, reorder, copy and delete from the screen (ADR 0027) —
        // each one commit through the fence writer.
        .route(
            "/api/morse/scenarios/{scenario}",
            get(get_morse_scenario)
                .patch(edit_morse_scenario)
                .delete(delete_morse_scenario),
        )
        .route(
            "/api/morse/scenarios/{scenario}/steps",
            put(save_morse_step),
        )
}

/// Morse's read model (§20): the derived catalogue and every scenario's
/// verdict. A read — it answers from the index and sends nothing.
async fn get_morse(
    State(state): State<Arc<AppState>>,
) -> Result<Json<dto::MorseReportDto>, ApiError> {
    let report = read_dit(&state, move |dit| {
        let report = dit.morse_report().map_err(ServerError::Dit)?;
        Ok(dto::morse_report_dto(&report))
    })
    .await?;
    Ok(Json(report))
}

async fn get_spec_candidates(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<String>>, ApiError> {
    let found = read_dit(&state, move |dit| {
        dit.morse_spec_candidates().map_err(ServerError::Dit)
    })
    .await?;
    Ok(Json(found))
}

async fn register_morse_spec(
    State(state): State<Arc<AppState>>,
    who: crate::team::Who,
    Json(input): Json<dto::MorseRegisterSpecDto>,
) -> Result<Json<dto::MorseReportDto>, ApiError> {
    let me = who.alias.clone();
    let report = write_dit(&state, move |dit| {
        dit.morse_register_spec(input.id.trim(), &input.path, input.repo.as_deref(), &me)
            .map_err(ServerError::Dit)?;
        Ok(dto::morse_report_dto(
            &dit.morse_report().map_err(ServerError::Dit)?,
        ))
    })
    .await?;
    Ok(Json(report))
}

async fn unregister_morse_spec(
    State(state): State<Arc<AppState>>,
    who: crate::team::Who,
    Path(id): Path<String>,
) -> Result<Json<dto::MorseReportDto>, ApiError> {
    let me = who.alias.clone();
    let report = write_dit(&state, move |dit| {
        dit.morse_unregister_spec(&id, &me)
            .map_err(ServerError::Dit)?;
        Ok(dto::morse_report_dto(
            &dit.morse_report().map_err(ServerError::Dit)?,
        ))
    })
    .await?;
    Ok(Json(report))
}

/// Fire one scenario. Refused hosts come back as a result, not an error:
/// the screen has to be able to say which host and what to run, and a 4xx
/// with a bare message would lose the shape of the run.
async fn run_morse(
    State(state): State<Arc<AppState>>,
    Path(scenario): Path<String>,
    Query(query): Query<EnvQuery>,
) -> Result<Json<dto::MorseRunDto>, ApiError> {
    let outcome = write_dit(&state, move |dit| {
        let outcome = dit
            .morse_run(&scenario, query.env.as_deref())
            .map_err(ServerError::Dit)?;
        Ok(dto::morse_run_dto(&outcome))
    })
    .await?;
    Ok(Json(outcome))
}

/// Which of this machine's environments to use. Chosen per request and
/// never remembered by the server: the choice is the page's, the values
/// stay in the local file.
#[derive(Debug, Deserialize)]
struct EnvQuery {
    env: Option<String>,
}

/// Fire one operation as a tab drafted it (ADR 0023). A refused host comes
/// back as a result, exactly as for Run.
async fn send_morse(
    State(state): State<Arc<AppState>>,
    Json(input): Json<dto::MorseSendDto>,
) -> Result<Json<dto::MorseRunDto>, ApiError> {
    let step = dto::morse_step_from(&input.step).map_err(ServerError::BadRequest)?;
    let target = match (step.operation, input.request) {
        (dit_core::StepTarget::Operation(operation), _) => {
            dit_core::SendTarget::Operation(operation)
        }
        (dit_core::StepTarget::Inline(id), Some(request)) => dit_core::SendTarget::Request {
            spec: request.spec,
            request: dit_core::InlineRequest {
                id,
                method: request.method,
                path: request.path,
                summary: None,
            },
        },
        (dit_core::StepTarget::Inline(_), None) => {
            return Err(ServerError::BadRequest(
                "an inline step is sent with its `request`: the spec, the method and the path"
                    .into(),
            )
            .into())
        }
    };
    let draft = dit_core::SendDraft {
        target,
        params: step.params,
        query: step.query,
        headers: step.headers,
        body: step.body,
        expect: step.expect,
        capture: step.capture,
    };
    let outcome = write_dit(&state, move |dit| {
        let outcome = dit
            .morse_send(&draft, input.env.as_deref())
            .map_err(ServerError::Dit)?;
        Ok(dto::morse_run_dto(&outcome))
    })
    .await?;
    Ok(Json(outcome))
}

/// This machine's environments by name, and the hosts it allows. Names
/// only — a value never leaves the local file through here (§20.6).
async fn get_morse_envs(
    State(state): State<Arc<AppState>>,
) -> Result<Json<dto::MorseEnvsDto>, ApiError> {
    let envs = read_dit(&state, move |dit| {
        let view = dit.morse_envs().map_err(ServerError::Dit)?;
        Ok(dto::morse_envs_dto(&view))
    })
    .await?;
    Ok(Json(envs))
}

async fn preview_morse_import(
    State(state): State<Arc<AppState>>,
    Json(input): Json<dto::MorseImportDto>,
) -> Result<Json<dto::MorseImportPreviewDto>, ApiError> {
    let source = input.source().map_err(ServerError::BadRequest)?;
    let preview = read_dit(&state, move |dit| {
        let report = dit
            .morse_import_preview(&source, input.spec.as_deref())
            .map_err(ServerError::Dit)?;
        let catalogue = dit.morse_report().map_err(ServerError::Dit)?;
        Ok(dto::import_preview_dto(&report, &catalogue))
    })
    .await?;
    Ok(Json(preview))
}

async fn morse_import(
    State(state): State<Arc<AppState>>,
    who: crate::team::Who,
    Json(input): Json<dto::MorseImportDto>,
) -> Result<Json<dto::MorseImportedDto>, ApiError> {
    let source = input.source().map_err(ServerError::BadRequest)?;
    let doc = input
        .doc
        .clone()
        .filter(|d| !d.trim().is_empty())
        .ok_or_else(|| {
            ServerError::BadRequest("say which document the scenarios go in (`doc`)".into())
        })?;
    let me = who.alias.clone();
    let done = write_dit(&state, move |dit| {
        let outcome = dit
            .morse_import(&source, input.spec.as_deref(), &doc, &me)
            .map_err(ServerError::Dit)?;
        Ok(dto::MorseImportedDto {
            scenarios: outcome.scenarios,
            notes: outcome.notes,
        })
    })
    .await?;
    Ok(Json(done))
}

async fn morse_import_env(
    State(state): State<Arc<AppState>>,
    Json(input): Json<dto::MorseImportEnvDto>,
) -> Result<Json<dto::MorseEnvImportedDto>, ApiError> {
    let done = write_dit(&state, move |dit| {
        let imported = dit
            .morse_import_env(&input.text)
            .map_err(ServerError::Dit)?;
        Ok(dto::MorseEnvImportedDto {
            name: imported.name,
            notes: imported.notes,
            envs: dto::morse_envs_dto(&dit.morse_envs().map_err(ServerError::Dit)?),
        })
    })
    .await?;
    Ok(Json(done))
}

async fn set_morse_env(
    State(state): State<Arc<AppState>>,
    Path(name): Path<String>,
    Json(input): Json<dto::MorseEnvSetDto>,
) -> Result<Json<dto::MorseEnvsDto>, ApiError> {
    let envs = write_dit(&state, move |dit| {
        let set = input
            .vars
            .into_iter()
            .map(|v| (v.name.trim().to_owned(), v.value))
            .collect();
        dit.morse_edit_env(
            &name,
            dit_core::EnvEdit::Upsert {
                server: input.server,
                set,
            },
        )
        .map_err(ServerError::Dit)?;
        Ok(dto::morse_envs_dto(
            &dit.morse_envs().map_err(ServerError::Dit)?,
        ))
    })
    .await?;
    Ok(Json(envs))
}

async fn edit_morse_env(
    State(state): State<Arc<AppState>>,
    Path(name): Path<String>,
    Json(input): Json<dto::MorseEnvEditDto>,
) -> Result<Json<dto::MorseEnvsDto>, ApiError> {
    let envs = write_dit(&state, move |dit| {
        let dto::MorseEnvEditDto::Rename { to } = input;
        dit.morse_edit_env(
            &name,
            dit_core::EnvEdit::Rename {
                to: to.trim().to_owned(),
            },
        )
        .map_err(ServerError::Dit)?;
        Ok(dto::morse_envs_dto(
            &dit.morse_envs().map_err(ServerError::Dit)?,
        ))
    })
    .await?;
    Ok(Json(envs))
}

async fn delete_morse_env(
    State(state): State<Arc<AppState>>,
    Path(name): Path<String>,
) -> Result<Json<dto::MorseEnvsDto>, ApiError> {
    let envs = write_dit(&state, move |dit| {
        dit.morse_edit_env(&name, dit_core::EnvEdit::Delete)
            .map_err(ServerError::Dit)?;
        Ok(dto::morse_envs_dto(
            &dit.morse_envs().map_err(ServerError::Dit)?,
        ))
    })
    .await?;
    Ok(Json(envs))
}

async fn get_morse_runs(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<dto::MorseRunDto>>, ApiError> {
    let runs = read_dit(&state, move |dit| {
        let runs = dit.morse_runs().map_err(ServerError::Dit)?;
        Ok(dto::morse_runs_dto(&runs))
    })
    .await?;
    Ok(Json(runs))
}

async fn get_morse_scenario(
    State(state): State<Arc<AppState>>,
    Path(scenario): Path<String>,
) -> Result<Json<dto::MorseScenarioDetailDto>, ApiError> {
    let detail = read_dit(&state, move |dit| {
        let detail = dit.morse_scenario(&scenario).map_err(ServerError::Dit)?;
        Ok(dto::morse_scenario_detail_dto(&detail))
    })
    .await?;
    Ok(Json(detail))
}

/// Save one step into its fence — replace by id, or append. One commit.
async fn save_morse_step(
    State(state): State<Arc<AppState>>,
    who: crate::team::Who,
    Path(scenario): Path<String>,
    Json(input): Json<dto::MorseSaveStepDto>,
) -> Result<Json<dto::MorseScenarioDetailDto>, ApiError> {
    let step = dto::morse_step_from(&input.step).map_err(ServerError::BadRequest)?;
    let request = input.define_request.as_ref().map(dto::inline_request_from);
    let me = who.alias.clone();
    let detail = write_dit(&state, move |dit| {
        dit.morse_save_step(&scenario, step, request, &me)
            .map_err(ServerError::Dit)?;
        let detail = dit.morse_scenario(&scenario).map_err(ServerError::Dit)?;
        Ok(dto::morse_scenario_detail_dto(&detail))
    })
    .await?;
    Ok(Json(detail))
}

async fn edit_morse_scenario(
    State(state): State<Arc<AppState>>,
    who: crate::team::Who,
    Path(scenario): Path<String>,
    Json(input): Json<dto::MorseScenarioEditDto>,
) -> Result<Json<dto::MorseScenarioDetailDto>, ApiError> {
    let me = who.alias.clone();
    let detail = write_dit(&state, move |dit| {
        let name = dit
            .morse_edit_scenario(&scenario, input.into(), &me)
            .map_err(ServerError::Dit)?;
        let detail = dit.morse_scenario(&name).map_err(ServerError::Dit)?;
        Ok(dto::morse_scenario_detail_dto(&detail))
    })
    .await?;
    Ok(Json(detail))
}

async fn delete_morse_scenario(
    State(state): State<Arc<AppState>>,
    who: crate::team::Who,
    Path(scenario): Path<String>,
) -> Result<StatusCode, ApiError> {
    let me = who.alias.clone();
    write_dit(&state, move |dit| {
        dit.morse_delete_scenario(&scenario, &me)
            .map_err(ServerError::Dit)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn create_morse_scenario(
    State(state): State<Arc<AppState>>,
    who: crate::team::Who,
    Json(input): Json<dto::MorseCreateDto>,
) -> Result<(StatusCode, Json<dto::MorseScenarioDetailDto>), ApiError> {
    let step = dto::morse_step_from(&input.step).map_err(ServerError::BadRequest)?;
    let me = who.alias.clone();
    let detail = write_dit(&state, move |dit| {
        dit.morse_create_scenario(
            &input.doc,
            &input.name,
            &input.spec_id,
            input.env.as_deref(),
            step,
            input
                .requests
                .iter()
                .flatten()
                .map(dto::inline_request_from)
                .collect(),
            &me,
        )
        .map_err(ServerError::Dit)?;
        let detail = dit.morse_scenario(&input.name).map_err(ServerError::Dit)?;
        Ok(dto::morse_scenario_detail_dto(&detail))
    })
    .await?;
    Ok((StatusCode::CREATED, Json(detail)))
}
