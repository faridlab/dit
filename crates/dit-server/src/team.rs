//! Team mode (ADR 0037): one team's server on a public URL. People sign in
//! with an alias and a password and get a session cookie; the local token
//! means nothing here. Every request is checked against the one host the
//! server is published at, and every write — sign-in included — and the live
//! socket must come from a page on that same origin.
//!
//! The cookie is `__Host-` prefixed, `HttpOnly`, `Secure` and
//! `SameSite=Strict`: no script can read it, no other site's request carries
//! it, and the browser refuses it unless it is set for exactly this host.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::Request;
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use dit_core::team::{Role, Sessions, Team, SESSION_IDLE_DAYS};
use serde::Deserialize;
use serde_json::json;

/// The session cookie's name. The `__Host-` prefix makes the browser refuse
/// it unless it is `Secure`, has `Path=/` and names no domain.
pub const SESSION_COOKIE: &str = "__Host-dit_session";

/// Failed sign-ins an alias gets within [`FAILURE_WINDOW`] before it must
/// wait, its right password included.
pub const LOGIN_FAILURES_ALLOWED: u32 = 5;

/// Failed sign-ins one client address gets in the same window — higher,
/// because an office behind one address is many people.
const ADDRESS_FAILURES_ALLOWED: u32 = 50;

const FAILURE_WINDOW: Duration = Duration::from_secs(15 * 60);

/// How long the first admin's setup link works.
const SETUP_VALID_FOR: Duration = Duration::from_secs(60 * 60);

/// Who made a request, as the guard established it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Actor {
    pub alias: String,
    pub name: String,
    pub role: Role,
}

/// Everything team mode needs, shared by the hub and every workspace router.
pub struct TeamGate {
    /// `https://dit.example.com` — what an `Origin` header must say.
    origin: String,
    /// `dit.example.com` — what a `Host` header must name.
    host: String,
    config_dir: PathBuf,
    sessions: Mutex<Sessions>,
    failures: Mutex<HashMap<String, (u32, Instant)>>,
    /// The first admin's one-time setup token, until it is used or expires.
    setup: Mutex<Option<(String, Instant)>>,
}

impl std::fmt::Debug for TeamGate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TeamGate")
            .field("origin", &self.origin)
            .finish_non_exhaustive()
    }
}

impl TeamGate {
    /// The gate for a server published at `public_url`, its people and
    /// sessions under `config_dir`. The URL must be `https://`, except for
    /// this machine (`http://localhost`, `http://127.0.0.1`) while trying it
    /// out; it names a host and nothing after it.
    pub fn open(public_url: &str, config_dir: &Path) -> Result<Arc<TeamGate>, String> {
        let (origin, host) = parse_public_url(public_url)?;
        let sessions = Sessions::load(config_dir).map_err(|e| e.to_string())?;
        Ok(Arc::new(TeamGate {
            origin,
            host,
            config_dir: config_dir.to_path_buf(),
            sessions: Mutex::new(sessions),
            failures: Mutex::new(HashMap::new()),
            setup: Mutex::new(None),
        }))
    }

    /// A one-time token for making the first admin, valid for an hour. Only
    /// a server with nobody on it yet issues one — after that, people join
    /// by an admin's invite.
    pub fn issue_setup_token(&self) -> Result<String, String> {
        let team = Team::load(&self.config_dir).map_err(|e| e.to_string())?;
        if !team.accounts().is_empty() {
            return Err("this server already has people — an admin invites the rest".into());
        }
        let token = dit_core::generate_token().map_err(|e| e.to_string())?;
        *self.setup.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((token.clone(), Instant::now() + SETUP_VALID_FOR));
        Ok(token)
    }

    /// Use up the setup token if `offered` is it and it has not expired.
    fn take_setup_token(&self, offered: &str) -> bool {
        let mut setup = self.setup.lock().unwrap_or_else(PoisonError::into_inner);
        let valid = setup
            .as_ref()
            .is_some_and(|(token, until)| Instant::now() < *until && same_bytes(token, offered));
        if valid {
            *setup = None;
        }
        valid
    }

    /// The hostname a `Host` header must name.
    pub fn host(&self) -> &str {
        &self.host
    }

    /// The guard for every request in team mode.
    pub async fn authenticate(self: Arc<Self>, mut req: Request<Body>, next: Next) -> Response {
        let path = req.uri().path().to_owned();
        let is_write = !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
        // A WebSocket handshake carries the cookie like any request; a
        // foreign page opening one is cross-site socket hijacking.
        if (is_write || path.ends_with("/api/events")) && !self.same_origin(&req) {
            return refuse(
                StatusCode::FORBIDDEN,
                "this request did not come from DIT's own page",
            );
        }
        // The page's shell and its static files hold no workspace data.
        if !path.contains("/api/") {
            return next.run(req).await;
        }
        // Signing in and the first admin's setup are how a person gets a
        // session; they cannot require one.
        if path == "/api/auth/login" || path == "/api/auth/setup" {
            return next.run(req).await;
        }
        let Some(actor) = self.actor(&req) else {
            return refuse(StatusCode::UNAUTHORIZED, "sign in to continue");
        };
        // Roles are checked here, for every route at once, so no handler can
        // forget: writes need a member, the server's own settings and its
        // workspaces need an admin. Signing out is nobody's change.
        if is_write && path != "/api/auth/logout" {
            if is_admin_path(&path) && !actor.role.can_admin() {
                return refuse(StatusCode::FORBIDDEN, "only an admin can change this");
            }
            if !actor.role.can_write() {
                return refuse(
                    StatusCode::FORBIDDEN,
                    "you can read this workspace but not change it — ask an admin",
                );
            }
        }
        req.extensions_mut().insert(actor);
        next.run(req).await
    }

    fn same_origin(&self, req: &Request<Body>) -> bool {
        let headers = req.headers();
        match headers.get(header::ORIGIN).and_then(|o| o.to_str().ok()) {
            Some(origin) => origin.eq_ignore_ascii_case(&self.origin),
            None => headers
                .get("sec-fetch-site")
                .and_then(|s| s.to_str().ok())
                .is_some_and(|s| s == "same-origin"),
        }
    }

    fn actor(&self, req: &Request<Body>) -> Option<Actor> {
        let id = session_cookie(req)?;
        let team = Team::load(&self.config_dir).ok()?;
        let account = self.sessions().check_now(&id, &team)?;
        Some(Actor {
            alias: account.alias,
            name: account.name,
            role: account.role,
        })
    }

    fn sessions(&self) -> std::sync::MutexGuard<'_, Sessions> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Seconds until `keys` may try again, when any of them has failed too
    /// often within the window.
    fn held_back(&self, keys: &[(String, u32)]) -> Option<u64> {
        let mut failures = self.failures.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        failures.retain(|_, (_, first)| now.duration_since(*first) < FAILURE_WINDOW);
        keys.iter()
            .filter_map(|(key, allowed)| {
                let (count, first) = failures.get(key)?;
                (count >= allowed).then(|| {
                    (FAILURE_WINDOW - now.duration_since(*first))
                        .as_secs()
                        .max(1)
                })
            })
            .max()
    }

    fn record_failure(&self, keys: &[(String, u32)]) {
        let mut failures = self.failures.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        for (key, _) in keys {
            failures.entry(key.clone()).or_insert((0, now)).0 += 1;
        }
    }

    fn forget_failures(&self, alias: &str) {
        self.failures
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&format!("alias:{alias}"));
    }
}

/// Paths only an admin may write to: the server's workspaces, people and
/// invites, and a workspace's settings. Matched on the path as the hub and
/// as a workspace router see it (`/w/<name>` prefix or not).
fn is_admin_path(path: &str) -> bool {
    let local = path
        .strip_prefix("/w/")
        .and_then(|rest| rest.split_once('/'))
        .map_or(path, |(_, rest)| rest);
    let local = local.trim_start_matches('/');
    local.starts_with("api/workspaces")
        || local.starts_with("api/people")
        || local.starts_with("api/invites")
        || local == "api/settings"
}

/// Who a request acts as, for attribution: the signed-in person on a team
/// server, this machine's alias on a local one (where whoever holds the
/// token is the owner of the machine). A team server that somehow reached a
/// handler without a person refuses rather than falling back to an alias.
#[derive(Debug, Clone)]
pub struct Who {
    pub alias: String,
    pub role: Role,
    /// Team mode: the alias is an account and cannot be renamed from a page.
    pub team: bool,
}

impl axum::extract::FromRequestParts<Arc<crate::state::AppState>> for Who {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &Arc<crate::state::AppState>,
    ) -> Result<Self, Self::Rejection> {
        match parts.extensions.get::<Actor>() {
            Some(actor) => Ok(Who {
                alias: actor.alias.clone(),
                role: actor.role,
                team: true,
            }),
            None if state.team.is_some() => {
                Err(refuse(StatusCode::UNAUTHORIZED, "sign in to continue"))
            }
            None => Ok(Who {
                alias: state.me(),
                role: Role::Admin,
                team: false,
            }),
        }
    }
}

/// `(origin, host)` from the public URL, or why it cannot be one.
fn parse_public_url(url: &str) -> Result<(String, String), String> {
    let bad = |why: &str| Err(format!("`{url}` cannot be the public URL: {why}"));
    let Some((scheme, rest)) = url.trim().split_once("://") else {
        return bad("write it in full, like https://dit.example.com");
    };
    let scheme = scheme.to_ascii_lowercase();
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    if !path.is_empty() {
        return bad("serve DIT at the root of its host, with nothing after the name");
    }
    if authority.is_empty() || authority.contains('@') || authority.contains('[') {
        return bad("it needs a host name");
    }
    let authority = authority.to_ascii_lowercase();
    let (host, port) = match authority.split_once(':') {
        Some((host, port)) => (host.to_owned(), Some(port.to_owned())),
        None => (authority.clone(), None),
    };
    if host.is_empty() || port.as_deref().is_some_and(|p| p.parse::<u16>().is_err()) {
        return bad("it needs a host name and, optionally, a port");
    }
    let local = host == "localhost" || host == "127.0.0.1";
    match scheme.as_str() {
        "https" => {}
        "http" if local => {}
        "http" => return bad("people sign in with passwords here, so it must be https"),
        _ => return bad("it must start with https://"),
    }
    // A browser leaves the default port out of `Origin`.
    let default = if scheme == "https" { "443" } else { "80" };
    let origin = match port.as_deref() {
        Some(p) if p != default => format!("{scheme}://{host}:{p}"),
        _ => format!("{scheme}://{host}"),
    };
    Ok((origin, host))
}

fn session_cookie(req: &Request<Body>) -> Option<String> {
    req.headers()
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|pair| {
            let (name, value) = pair.trim().split_once('=')?;
            (name == SESSION_COOKIE && !value.is_empty()).then(|| value.to_owned())
        })
}

fn refuse(status: StatusCode, reason: &str) -> Response {
    (status, Json(json!({ "error": reason }))).into_response()
}

fn not_a_team_server() -> Response {
    refuse(StatusCode::NOT_FOUND, "this DIT is not a team server")
}

/// The client address a failed sign-in is counted against: the last hop the
/// reverse proxy recorded, since team mode listens only behind one.
fn client_address(req: &axum::http::HeaderMap) -> String {
    req.get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit(',').next())
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "direct".to_owned())
}

#[derive(Deserialize)]
pub struct LoginDto {
    alias: String,
    password: String,
}

// The password never reaches a log, however the body is printed.
impl std::fmt::Debug for LoginDto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoginDto")
            .field("alias", &self.alias)
            .finish_non_exhaustive()
    }
}

/// `POST /api/auth/login`.
pub async fn login(
    gate: Option<Arc<TeamGate>>,
    headers: axum::http::HeaderMap,
    body: LoginDto,
) -> Response {
    let Some(gate) = gate else {
        return not_a_team_server();
    };
    let alias = body.alias.trim().to_ascii_lowercase();
    let keys = [
        (format!("alias:{alias}"), LOGIN_FAILURES_ALLOWED),
        (
            format!("address:{}", client_address(&headers)),
            ADDRESS_FAILURES_ALLOWED,
        ),
    ];
    if let Some(wait) = gate.held_back(&keys) {
        let mut res = refuse(
            StatusCode::TOO_MANY_REQUESTS,
            "too many attempts — wait a few minutes and try again",
        );
        if let Ok(value) = HeaderValue::from_str(&wait.to_string()) {
            res.headers_mut().insert(header::RETRY_AFTER, value);
        }
        return res;
    }
    // Argon2 is deliberately slow; keep it off the async workers.
    let config = gate.config_dir.clone();
    let checking = alias.clone();
    let verified = tokio::task::spawn_blocking(move || {
        Team::load(&config)
            .ok()
            .and_then(|team| team.verify(&checking, &body.password).cloned())
    })
    .await
    .ok()
    .flatten();
    let Some(account) = verified else {
        gate.record_failure(&keys);
        tracing::warn!("failed sign-in for `{alias}`");
        // One answer for "no such person" and "wrong password".
        return refuse(
            StatusCode::UNAUTHORIZED,
            "that alias and password do not match",
        );
    };
    gate.forget_failures(&alias);
    signed_in(&gate, &account)
}

#[derive(Deserialize)]
pub struct SetupDto {
    token: String,
    alias: String,
    name: String,
    email: String,
    password: String,
}

// Neither the token nor the password reaches a log.
impl std::fmt::Debug for SetupDto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SetupDto")
            .field("alias", &self.alias)
            .finish_non_exhaustive()
    }
}

/// `POST /api/auth/setup`: the first admin, from the link `dit serve --init`
/// printed. Signs them in.
pub async fn setup(gate: Option<Arc<TeamGate>>, body: SetupDto) -> Response {
    let Some(gate) = gate else {
        return not_a_team_server();
    };
    if !gate.take_setup_token(&body.token) {
        return refuse(
            StatusCode::FORBIDDEN,
            "this setup link is used or expired — run `dit serve --init` again",
        );
    }
    let config = gate.config_dir.clone();
    let made = tokio::task::spawn_blocking(move || {
        let mut team = Team::load(&config)?;
        if !team.accounts().is_empty() {
            return Err(dit_core::DitError::Refuse(
                "this server already has people".into(),
            ));
        }
        team.add(
            dit_core::team::NewAccount {
                alias: body.alias.trim().to_owned(),
                name: body.name.trim().to_owned(),
                email: body.email.trim().to_owned(),
                role: Role::Admin,
            },
            &body.password,
        )
        .cloned()
    })
    .await;
    let account = match made {
        Ok(Ok(account)) => account,
        Ok(Err(e)) => return refuse(StatusCode::BAD_REQUEST, &e.to_string()),
        Err(_) => return refuse(StatusCode::INTERNAL_SERVER_ERROR, "setup failed"),
    };
    signed_in(&gate, &account)
}

/// The response that signs `account` in: a new session in its cookie.
fn signed_in(gate: &TeamGate, account: &dit_core::team::Account) -> Response {
    let id = match gate.sessions().start_now(&account.alias) {
        Ok(id) => id,
        Err(e) => return refuse(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    };
    let cookie = format!(
        "{SESSION_COOKIE}={id}; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age={}",
        SESSION_IDLE_DAYS * 86_400
    );
    let mut res = Json(json!({
        "alias": account.alias,
        "name": account.name,
        "role": account.role.as_str(),
    }))
    .into_response();
    if let Ok(value) = HeaderValue::from_str(&cookie) {
        res.headers_mut().insert(header::SET_COOKIE, value);
    }
    res
}

/// Equal strings, compared in time that does not depend on where they differ.
fn same_bytes(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// `POST /api/auth/logout`: the session ends and the cookie is cleared.
pub async fn logout(gate: Option<Arc<TeamGate>>, req: Request<Body>) -> Response {
    let Some(gate) = gate else {
        return not_a_team_server();
    };
    if let Some(id) = session_cookie(&req) {
        let _ = gate.sessions().end(&id);
    }
    let mut res = StatusCode::NO_CONTENT.into_response();
    res.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_static(
            "__Host-dit_session=; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=0",
        ),
    );
    res
}

/// `GET /api/auth/me`: who is signed in.
pub async fn me(actor: Option<Extension<Actor>>) -> Response {
    match actor {
        Some(Extension(actor)) => Json(json!({
            "alias": actor.alias,
            "name": actor.name,
            "role": actor.role.as_str(),
        }))
        .into_response(),
        None => not_a_team_server(),
    }
}
