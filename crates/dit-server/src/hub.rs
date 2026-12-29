//! One server, many workspaces (ADR 0028).
//!
//! The hub sits in front of the per-workspace router `app()` has always
//! built: `/w/<name>/…` is handed — prefix taken off — to that workspace's
//! router, opened on first use with its own index and watcher, and
//! `/api/workspaces` manages the per-machine list. Static files are shared,
//! and so are the guards: one token and one set of local hostnames for the
//! whole process.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{Request, StatusCode, Uri};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{any, delete, get, post};
use axum::{Json, Router};
use dit_core::{Dit, DitError, Registry};
use serde::{Deserialize, Serialize};
use tower::ServiceExt;
use ts_rs::TS;

use crate::folder_dialog::FolderChooser;
use crate::security::Guard;
use crate::state::AppState;

/// How the hub is set up.
pub struct HubOptions {
    pub token: String,
    /// The address bound to; its name joins the local hostnames.
    pub bind_host: String,
    /// `--me`, which beats each workspace's own alias.
    pub me: Option<String>,
    /// Where `workspaces.yaml` lives.
    pub config_dir: PathBuf,
    /// Where "New workspace" puts a workspace.
    pub workspace_root: PathBuf,
    /// This binary, registered as each new workspace's merge driver.
    pub driver: PathBuf,
    /// Start each opened workspace's watcher (off in tests).
    pub live_updates: bool,
    /// The system's folder dialog (ADR 0030), when this machine has one.
    /// Used only while the server is bound to this machine.
    pub folder_chooser: Option<FolderChooser>,
    /// Team mode (ADR 0037): `dit serve`. `None` is `dit ui`.
    pub team: Option<Arc<crate::team::TeamGate>>,
    /// Whose `~/.ssh` holds the key a team server clones and syncs with —
    /// the server user's home; a test's own folder in tests.
    pub ssh_home: PathBuf,
}

// The token never appears in a debug dump, not even masked (as AppState).
impl std::fmt::Debug for HubOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HubOptions")
            .field("bind_host", &self.bind_host)
            .field("config_dir", &self.config_dir)
            .field("workspace_root", &self.workspace_root)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for Hub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hub")
            .field("options", &self.options)
            .finish_non_exhaustive()
    }
}

pub struct Hub {
    guard: Arc<Guard>,
    options: HubOptions,
    /// Routers of the workspaces opened so far, by name.
    open: Mutex<BTreeMap<String, Router>>,
    /// Held while a folder dialog is open: one at a time.
    choosing: Mutex<()>,
}

impl Hub {
    pub fn new(options: HubOptions) -> Arc<Hub> {
        let mut allowed = crate::state::local_host_names();
        let name = crate::state::host_hostname(&options.bind_host);
        if !allowed.contains(&name) {
            allowed.push(name);
        }
        Arc::new(Hub {
            guard: Arc::new(Guard {
                token: options.token.clone(),
                allowed_hosts: allowed,
                team: options.team.clone(),
            }),
            options,
            open: Mutex::new(BTreeMap::new()),
            choosing: Mutex::new(()),
        })
    }

    /// The folder dialog, if this server may open one: a server reachable
    /// from the network never puts a window on this machine's screen at
    /// another device's request (ADR 0030).
    fn chooser(&self) -> Option<FolderChooser> {
        let local = matches!(self.options.bind_host.as_str(), "localhost" | "::1")
            || self.options.bind_host.starts_with("127.");
        if local {
            self.options.folder_chooser.clone()
        } else {
            None
        }
    }

    fn registry(&self) -> Result<Registry, HubError> {
        Registry::load(&self.options.config_dir).map_err(HubError::Dit)
    }

    /// The router of workspace `name`, opening it on first use.
    fn router_for(&self, name: &str) -> Result<Router, HubError> {
        if let Some(router) = self.lock().get(name) {
            return Ok(router.clone());
        }
        let registry = self.registry()?;
        let entry = registry.get(name).ok_or_else(|| {
            HubError::NotFound(format!("no workspace called `{name}` on this machine"))
        })?;
        let mut dit = Dit::open_for_ui(&entry.path).map_err(HubError::Dit)?;
        // A team server serves workspaces, confined to their own content
        // (ADR 0037): a plain repository's code map would put the server's
        // disk in a browser, and a workspace's `repos:` must not open any
        // other checkout on it.
        if self.options.team.is_some() {
            if dit.code_only() {
                return Err(HubError::NotFound(format!(
                    "`{name}` is not a DIT workspace, and a team server serves only workspaces"
                )));
            }
            dit.confine().map_err(HubError::Dit)?;
            dit.commit_for_team(&self.options.config_dir);
        }
        let me = self
            .options
            .me
            .clone()
            .or_else(|| dit.me())
            .or_else(|| std::env::var("USER").ok())
            .unwrap_or_else(|| "unknown".into());
        let code_only = dit.code_only();
        let state = AppState::with_guard(dit, &me, &self.guard);
        if self.options.live_updates && !code_only {
            state.start_live_updates();
        }
        let router = crate::routes::app(state);
        self.lock().insert(name.to_owned(), router.clone());
        Ok(router)
    }

    /// Forget an opened workspace — after it is removed from the list.
    fn close(&self, name: &str) {
        self.lock().remove(name);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Router>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The hub's routes, behind the same guards as every workspace's.
pub fn hub_app(hub: Arc<Hub>) -> Router {
    let guard = hub.guard.clone();
    Router::new()
        .route(
            "/api/workspaces",
            get(list_workspaces).post(create_workspace),
        )
        .route("/api/workspaces/add", post(add_workspace))
        .route("/api/workspaces/choose-folder", post(choose_folder))
        .route("/api/workspaces/{name}", delete(remove_workspace))
        .route("/api/workspaces/{name}/default", post(set_default))
        .route("/api/workspaces/clone", post(clone_workspace))
        .route("/api/server/key", get(server_key))
        .route("/api/auth/login", post(auth_login))
        .route("/api/auth/setup", post(auth_setup))
        .route("/api/auth/join", post(auth_join))
        .route("/api/auth/reset", post(auth_reset))
        .route("/api/people/{alias}/reset", post(people_reset))
        .route("/api/invites", get(invites_list).post(invites_create))
        .route("/api/invites/{id}", delete(invites_revoke))
        .route("/api/people", get(people_list))
        .route(
            "/api/people/{alias}",
            axum::routing::patch(people_role).delete(people_remove),
        )
        .route("/api/auth/logout", post(auth_logout))
        .route("/api/auth/me", get(crate::team::me))
        .route("/api/{*rest}", any(no_workspace_here))
        .route("/", get(root))
        // `/w/<name>/…` is matched by hand in the fallback, not as a route:
        // a route's path parameters ride along in the request's extensions,
        // and the workspace's router would count `name` and `rest` with its
        // own — every handler taking a path parameter answered 500.
        .fallback(dispatch)
        .layer(axum::middleware::from_fn_with_state(
            guard.clone(),
            crate::security::require_token,
        ))
        .layer(axum::middleware::from_fn_with_state(
            guard,
            crate::security::require_local_host,
        ))
        .layer(axum::middleware::from_fn(crate::security::security_headers))
        .with_state(hub)
}

// ---- signing in (team mode, ADR 0037) ----------------------------------------

async fn auth_login(
    State(hub): State<Arc<Hub>>,
    headers: axum::http::HeaderMap,
    Json(body): Json<crate::team::LoginDto>,
) -> Response {
    crate::team::login(hub.options.team.clone(), headers, body).await
}

async fn auth_setup(
    State(hub): State<Arc<Hub>>,
    Json(body): Json<crate::team::SetupDto>,
) -> Response {
    crate::team::setup(hub.options.team.clone(), body).await
}

async fn auth_join(
    State(hub): State<Arc<Hub>>,
    Json(body): Json<crate::team::JoinDto>,
) -> Response {
    crate::team::join(hub.options.team.clone(), body).await
}

async fn auth_reset(
    State(hub): State<Arc<Hub>>,
    headers: axum::http::HeaderMap,
    Json(body): Json<crate::team::ResetDto>,
) -> Response {
    crate::team::reset_password(hub.options.team.clone(), headers, body).await
}

async fn people_reset(
    State(hub): State<Arc<Hub>>,
    axum::Extension(by): axum::Extension<crate::team::Actor>,
    Path(alias): Path<String>,
) -> Response {
    crate::team::create_reset(hub.options.team.clone(), by, alias).await
}

async fn invites_list(State(hub): State<Arc<Hub>>) -> Response {
    crate::team::list_invites(hub.options.team.clone()).await
}

async fn invites_create(
    State(hub): State<Arc<Hub>>,
    axum::Extension(by): axum::Extension<crate::team::Actor>,
    Json(body): Json<crate::team::NewInviteDto>,
) -> Response {
    crate::team::create_invite(hub.options.team.clone(), by, body).await
}

async fn invites_revoke(State(hub): State<Arc<Hub>>, Path(id): Path<String>) -> Response {
    crate::team::revoke_invite(hub.options.team.clone(), id).await
}

async fn people_list(State(hub): State<Arc<Hub>>) -> Response {
    crate::team::list_people(hub.options.team.clone()).await
}

async fn people_role(
    State(hub): State<Arc<Hub>>,
    axum::Extension(by): axum::Extension<crate::team::Actor>,
    Path(alias): Path<String>,
    Json(body): Json<crate::team::RoleDto>,
) -> Response {
    crate::team::set_role(hub.options.team.clone(), by, alias, body).await
}

async fn people_remove(
    State(hub): State<Arc<Hub>>,
    axum::Extension(by): axum::Extension<crate::team::Actor>,
    Path(alias): Path<String>,
) -> Response {
    crate::team::remove_person(hub.options.team.clone(), by, alias).await
}

async fn auth_logout(State(hub): State<Arc<Hub>>, req: Request<Body>) -> Response {
    crate::team::logout(hub.options.team.clone(), req).await
}

// ---- the list ---------------------------------------------------------------

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct WorkspaceDto {
    pub name: String,
    pub path: String,
    /// The last background sync, when this machine has synced it (ADR 0036).
    pub sync: Option<WorkspaceSyncDto>,
}

/// How a workspace's last background sync went.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct WorkspaceSyncDto {
    pub state: String,
    pub detail: String,
    /// Seconds since the epoch.
    #[ts(type = "number")]
    pub at: u64,
    /// A person must act — a stray file, a conflict, a failure (ADR 0037's
    /// "Needs attention").
    pub needs_attention: bool,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct CloneWorkspaceDto {
    pub name: String,
    /// `git@host:org/repo.git` or `https://host/org/repo.git`.
    pub url: String,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ServerKeyDto {
    /// The line to paste into the forge as a deploy key.
    pub public_key: String,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct WorkspacesDto {
    pub workspaces: Vec<WorkspaceDto>,
    pub default: Option<String>,
    /// Where "New workspace" puts one unless a folder is chosen.
    pub root: String,
    /// Whether "Choose folder…" can open the system's dialog (ADR 0030).
    pub can_choose_folder: bool,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct NewWorkspaceDto {
    pub name: String,
    /// The folder to make it in, instead of the default root. Must exist.
    #[serde(default)]
    #[ts(optional)]
    pub at: Option<String>,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct ChooseFolderDto {
    /// What the folder is for — it words the dialog's prompt.
    #[serde(default)]
    #[ts(optional)]
    pub purpose: Option<FolderPurpose>,
}

#[derive(Debug, Clone, Copy, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum FolderPurpose {
    New,
    Add,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct FolderChosenDto {
    /// `null` when the person cancelled.
    pub path: Option<String>,
    /// The chosen folder already is a DIT workspace — "New workspace" must
    /// not make another inside it; the page offers to add it instead.
    pub is_workspace: bool,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct AddWorkspaceDto {
    pub path: String,
    #[serde(default)]
    #[ts(optional)]
    pub name: Option<String>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct WorkspaceAddedDto {
    pub name: String,
}

fn list_dto(hub: &Hub, registry: &Registry) -> WorkspacesDto {
    WorkspacesDto {
        workspaces: registry
            .workspaces()
            .iter()
            .map(|w| WorkspaceDto {
                name: w.name.clone(),
                path: w.path.display().to_string(),
                sync: dit_core::last_sync_of(&w.path).map(|last| WorkspaceSyncDto {
                    needs_attention: last.needs_attention(),
                    state: last.state,
                    detail: last.detail,
                    at: last.at,
                }),
            })
            .collect(),
        default: registry.default_entry().map(|w| w.name.clone()),
        root: hub.options.workspace_root.display().to_string(),
        can_choose_folder: hub.chooser().is_some(),
    }
}

async fn list_workspaces(
    State(hub): State<Arc<Hub>>,
    actor: Option<axum::Extension<crate::team::Actor>>,
) -> Result<Json<WorkspacesDto>, HubError> {
    // Reading how the last syncs went asks git about each workspace first.
    let hub2 = hub.clone();
    let mut list =
        tokio::task::spawn_blocking(move || Ok::<_, HubError>(list_dto(&hub2, &hub2.registry()?)))
            .await
            .map_err(|_| HubError::Internal("the workspace list task failed".into()))??;
    // git's own message names the forge, the repository and files on the
    // server: on a team server, an admin's to read.
    if hub.options.team.is_some() && !actor.is_some_and(|a| a.role.can_admin()) {
        for sync in list.workspaces.iter_mut().filter_map(|w| w.sync.as_mut()) {
            sync.detail.clear();
        }
    }
    Ok(Json(list))
}

/// `POST /api/workspaces/clone` (team mode, admin — ADR 0037): a workspace
/// from the team's forge, cloned under the server's root and synced.
async fn clone_workspace(
    State(hub): State<Arc<Hub>>,
    Json(input): Json<CloneWorkspaceDto>,
) -> Result<(StatusCode, Json<WorkspacesDto>), HubError> {
    if hub.options.team.is_none() {
        return Err(HubError::NotFound(
            "only a team server clones a workspace — on your own machine, `git clone` it".into(),
        ));
    }
    let hub2 = hub.clone();
    let list = tokio::task::spawn_blocking(move || -> Result<WorkspacesDto, HubError> {
        let mut registry = hub2.registry()?;
        registry
            .clone_workspace(
                input.name.trim(),
                &input.url,
                &hub2.options.workspace_root,
                &hub2.options.driver,
            )
            .map_err(HubError::Dit)?;
        Ok(list_dto(&hub2, &registry))
    })
    .await
    .map_err(|_| HubError::Internal("the clone task failed".into()))??;
    Ok((StatusCode::CREATED, Json(list)))
}

/// `GET /api/server/key` (team mode, admin): the server's SSH public key,
/// made the first time it is asked for.
async fn server_key(State(hub): State<Arc<Hub>>) -> Result<Json<ServerKeyDto>, HubError> {
    if hub.options.team.is_none() {
        return Err(HubError::NotFound(
            "only a team server has a deploy key".into(),
        ));
    }
    let home = hub.options.ssh_home.clone();
    let public_key = tokio::task::spawn_blocking(move || dit_core::server_ssh_key(&home))
        .await
        .map_err(|_| HubError::Internal("the key task failed".into()))?
        .map_err(HubError::Dit)?;
    Ok(Json(ServerKeyDto { public_key }))
}

async fn create_workspace(
    State(hub): State<Arc<Hub>>,
    Json(input): Json<NewWorkspaceDto>,
) -> Result<(StatusCode, Json<WorkspacesDto>), HubError> {
    // A team server's workspaces live under its root; a page never names a
    // folder on the server's disk (ADR 0037).
    if hub.options.team.is_some() && input.at.as_deref().is_some_and(|a| !a.trim().is_empty()) {
        return Err(HubError::Forbidden(
            "a team server keeps its workspaces in its own folder — leave the folder out".into(),
        ));
    }
    let hub2 = hub.clone();
    let list = tokio::task::spawn_blocking(move || -> Result<WorkspacesDto, HubError> {
        let mut registry = hub2.registry()?;
        let root = match input.at.as_deref().map(str::trim).filter(|a| !a.is_empty()) {
            None => hub2.options.workspace_root.clone(),
            Some(at) => {
                let at = PathBuf::from(at);
                // A chosen place, not one to be made up: it must be there.
                if !at.is_absolute() || !at.is_dir() {
                    return Err(HubError::Dit(DitError::Refuse(format!(
                        "{} is not a folder on this machine",
                        at.display()
                    ))));
                }
                at
            }
        };
        registry
            .create(input.name.trim(), &root, &hub2.options.driver)
            .map_err(HubError::Dit)?;
        Ok(list_dto(&hub2, &registry))
    })
    .await
    .map_err(|_| HubError::Internal("the workspace task failed".into()))??;
    Ok((StatusCode::CREATED, Json(list)))
}

async fn add_workspace(
    State(hub): State<Arc<Hub>>,
    Json(input): Json<AddWorkspaceDto>,
) -> Result<Json<WorkspaceAddedDto>, HubError> {
    let mut registry = hub.registry()?;
    // The browser's rule (ADR 0028): only a folder that already is a
    // workspace — never a repository that would open as a code map.
    let name = registry
        .add(
            input.name.as_deref(),
            &PathBuf::from(input.path.trim()),
            true,
        )
        .map_err(HubError::Dit)?;
    Ok(Json(WorkspaceAddedDto { name }))
}

/// Open the system's folder dialog and answer the folder a person picked
/// (ADR 0030). The dialog blocks, so it runs off the async threads.
async fn choose_folder(
    State(hub): State<Arc<Hub>>,
    Json(input): Json<ChooseFolderDto>,
) -> Result<Json<FolderChosenDto>, HubError> {
    let Some(chooser) = hub.chooser() else {
        return Err(HubError::NotFound(
            "this server cannot open a folder dialog — type the path instead".into(),
        ));
    };
    let prompt = match input.purpose {
        Some(FolderPurpose::Add) => "Choose a DIT workspace folder",
        _ => "Choose where the new workspace goes",
    };
    let hub2 = hub.clone();
    let chosen = tokio::task::spawn_blocking(move || {
        let Ok(_open) = hub2.choosing.try_lock() else {
            return Err(HubError::Busy("a folder dialog is already open".into()));
        };
        chooser(prompt).map_err(HubError::Internal)
    })
    .await
    .map_err(|_| HubError::Internal("the folder dialog task failed".into()))??;
    let is_workspace = chosen
        .as_deref()
        .is_some_and(|p| Dit::is_workspace(p).unwrap_or(false));
    Ok(Json(FolderChosenDto {
        path: chosen.map(|p| p.display().to_string()),
        is_workspace,
    }))
}

async fn remove_workspace(
    State(hub): State<Arc<Hub>>,
    Path(name): Path<String>,
) -> Result<Json<WorkspacesDto>, HubError> {
    let mut registry = hub.registry()?;
    registry.remove(&name).map_err(HubError::Dit)?;
    hub.close(&name);
    Ok(Json(list_dto(&hub, &registry)))
}

async fn set_default(
    State(hub): State<Arc<Hub>>,
    Path(name): Path<String>,
) -> Result<Json<WorkspacesDto>, HubError> {
    let mut registry = hub.registry()?;
    registry.set_default(&name).map_err(HubError::Dit)?;
    Ok(Json(list_dto(&hub, &registry)))
}

// ---- dispatch ---------------------------------------------------------------

/// `/` goes to the default workspace; with none, the shell's first-run page.
async fn root(State(hub): State<Arc<Hub>>, uri: Uri) -> Response {
    match hub
        .registry()
        .ok()
        .and_then(|r| r.default_entry().map(|w| w.name.clone()))
    {
        Some(name) => Redirect::temporary(&format!("/w/{name}/")).into_response(),
        None => crate::routes::serve_uri(uri).await,
    }
}

/// Every other API path lives under a workspace. Answering the page's
/// shell here would hand a script HTML where it expects JSON.
async fn no_workspace_here() -> HubError {
    HubError::NotFound(
        "no workspace is open at this address — the workspace API lives under /w/<name>/api".into(),
    )
}

/// `/w/<name>/<rest>` goes to workspace `name` as `/<rest>`; `/w/<name>`
/// gains its slash; anything else is the shell's static files.
async fn dispatch(State(hub): State<Arc<Hub>>, req: Request<Body>) -> Response {
    let path = req.uri().path().to_owned();
    let Some(after) = path.strip_prefix("/w/") else {
        return crate::routes::serve_uri(req.uri().clone()).await;
    };
    match after.split_once('/') {
        Some((name, rest)) if !name.is_empty() => forward(&hub, name, rest, req).await,
        None if !after.is_empty() => Redirect::permanent(&format!("/w/{after}/")).into_response(),
        _ => crate::routes::serve_uri(req.uri().clone()).await,
    }
}

/// Hand a request to workspace `name` as if it had arrived at `/<rest>`.
/// Extensions ride along, so a WebSocket upgrade still upgrades.
async fn forward(hub: &Arc<Hub>, name: &str, rest: &str, req: Request<Body>) -> Response {
    let hub2 = hub.clone();
    let owned = name.to_owned();
    let router = match tokio::task::spawn_blocking(move || hub2.router_for(&owned)).await {
        Ok(Ok(router)) => router,
        Ok(Err(e)) => return e.into_response(),
        Err(_) => return HubError::Internal("the workspace task failed".into()).into_response(),
    };
    let (mut parts, body) = req.into_parts();
    let path_and_query = match parts.uri.query() {
        Some(q) => format!("/{rest}?{q}"),
        None => format!("/{rest}"),
    };
    parts.uri = match path_and_query.parse() {
        Ok(uri) => uri,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    match router.oneshot(Request::from_parts(parts, body)).await {
        Ok(response) => response,
        Err(never) => match never {},
    }
}

// ---- errors -----------------------------------------------------------------

#[derive(Debug)]
pub enum HubError {
    Dit(DitError),
    NotFound(String),
    /// Not on this kind of server (team mode, ADR 0037).
    Forbidden(String),
    Busy(String),
    Internal(String),
}

impl IntoResponse for HubError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            HubError::NotFound(m) => (StatusCode::NOT_FOUND, m),
            HubError::Forbidden(m) => (StatusCode::FORBIDDEN, m),
            HubError::Dit(e @ (DitError::NotFound(_) | DitError::Missing(_))) => {
                (StatusCode::NOT_FOUND, e.to_string())
            }
            HubError::Dit(e @ DitError::Refuse(_)) => (StatusCode::BAD_REQUEST, e.to_string()),
            HubError::Dit(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
            HubError::Busy(m) => (StatusCode::CONFLICT, m),
            HubError::Internal(m) => (StatusCode::INTERNAL_SERVER_ERROR, m),
        };
        (status, Json(serde_json::json!({ "error": message }))).into_response()
    }
}
