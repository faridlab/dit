//! Every route. Handlers are thin: authenticate (middleware), park the
//! workspace work on the blocking pool, map the error, shape the JSON.
//! The blocking pool matters because the facade is sync — a git status or
//! an index rebuild must never stall the async runtime other requests
//! share.
//!
//! One file per area — `issues`, `docs`, `releases`, `activity`, `flow`,
//! `code`, `morse`, `workspace` (status, schema, settings, live updates) —
//! each with its own `router()`; `ui` serves the page itself. How an error
//! becomes a status code lives in one place, `crate::error`.

use std::sync::Arc;

use axum::routing::any;
use axum::Router;
use dit_core::Dit;

use crate::error::{CResult, ServerError};
use crate::state::AppState;

mod activity;
mod code;
mod docs;
mod flow;
mod issues;
mod morse;
mod releases;
mod ui;
mod workspace;

pub use crate::error::ApiError;
pub(crate) use ui::serve_uri;

/// Build the whole application. Each area's router writes its routes flat
/// with their full `/api/...` paths and they are merged, never nested under
/// a prefix — a layer inside a `nest` sees the path *after* the prefix is
/// stripped, which would leave middleware and route tables disagreeing
/// about what "this path" is.
///
/// The layer order is: security headers (outermost, so even a rejection
/// carries the CSP), then the Host check, then token auth, then handlers.
pub fn app(state: Arc<AppState>) -> Router {
    let guard = Arc::new(crate::security::Guard {
        token: state.token.clone(),
        allowed_hosts: state.allowed_hosts.clone(),
        team: state.team.clone(),
    });
    Router::new()
        .merge(workspace::router())
        .merge(issues::router())
        .merge(docs::router())
        .merge(releases::router())
        .merge(activity::router())
        .merge(flow::router())
        .merge(code::router())
        .merge(morse::router())
        // Every other API path is a JSON 404 — never the page's shell with
        // a 200, which a client would read as an answer.
        .route("/api/{*rest}", any(unknown_api))
        .fallback(serve_uri)
        .layer(axum::middleware::from_fn_with_state(
            guard.clone(),
            crate::security::require_token,
        ))
        .layer(axum::middleware::from_fn_with_state(
            guard,
            crate::security::require_local_host,
        ))
        .layer(axum::middleware::from_fn(crate::security::security_headers))
        .with_state(state)
}

/// Run read-only workspace work on the blocking pool. The mutex is taken
/// inside the blocking thread, never held across an await.
async fn read_dit<T, F>(state: &Arc<AppState>, f: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    F: FnOnce(&mut Dit) -> CResult<T> + Send + 'static,
{
    let dit = state.dit.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        let mut guard = match dit.lock() {
            Ok(guard) => guard,
            // A panic in another request leaves the lock poisoned. The
            // workspace files are fine — git is the truth — but this
            // process should not pretend to keep serving them.
            Err(_) => {
                return Err(ApiError::internal(
                    "the workspace crashed during an earlier request — restart dit-server",
                ))
            }
        };
        guard.recover_cache().map_err(ServerError::Dit)?;
        f(&mut guard).map_err(ApiError::from)
    })
    .await
    .map_err(|_| ApiError::internal("workspace task failed"))?;
    outcome
}

/// Like `read_dit`, and announces the index change to every connected
/// client when the work succeeds.
async fn write_dit<T, F>(state: &Arc<AppState>, f: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    F: FnOnce(&mut Dit) -> CResult<T> + Send + 'static,
{
    // A repository served as a code map is not a workspace: a write would put
    // DIT files into someone's source tree.
    let out = read_dit(state, move |dit| {
        if dit.code_only() {
            return Err(ServerError::Dit(dit_core::DitError::Refuse(
                "this is a code map of a repository, not a DIT workspace — nothing is written \
                 here; run `dit init` to make it one"
                    .into(),
            )));
        }
        f(dit)
    })
    .await?;
    state.announce();
    Ok(out)
}

async fn unknown_api() -> ApiError {
    ApiError::not_found("no such API endpoint on this server".to_owned())
}
