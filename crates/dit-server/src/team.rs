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
use dit_core::team::{Invites, NewAccount, Resets, Role, Sessions, Team, SESSION_IDLE_DAYS};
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
#[derive(Clone, PartialEq, Eq)]
pub struct Actor {
    pub alias: String,
    pub name: String,
    pub role: Role,
    /// The session the request came on, to ask again whether it still
    /// stands once a change has waited its turn.
    session: String,
}

// The session is a key to the account; it never reaches a log.
impl std::fmt::Debug for Actor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Actor")
            .field("alias", &self.alias)
            .field("role", &self.role)
            .finish_non_exhaustive()
    }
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
    /// Held while the accounts, invites or reset links file is read, changed
    /// and written, so two admins clicking at once cannot lose one change.
    /// Taken by [`TeamGate::edit`] only.
    editing: Mutex<()>,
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
            editing: Mutex::new(()),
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

    /// A one-time link that lets `alias` set a new password, made by the
    /// server's operator from the terminal, for an admin nobody is left to
    /// help. The account is not touched until it is used.
    pub fn operator_reset_link(&self, alias: &str) -> Result<String, dit_core::DitError> {
        let _editing = self.edit();
        // Not an alias anybody can have.
        Ok(self.new_reset_link(alias, "(the server)")?.0)
    }

    /// A reset link for `alias`, by `by`, and when it stops working (seconds
    /// since the epoch). The caller holds `editing` and has made sure that
    /// `by` may.
    fn new_reset_link(&self, alias: &str, by: &str) -> Result<(String, i64), dit_core::DitError> {
        if Team::load(&self.config_dir)?.get(alias).is_none() {
            return Err(dit_core::DitError::Missing(format!("person `{alias}`")));
        }
        let (token, expires) = Resets::load(&self.config_dir)?.create(alias, by, time_now())?;
        tracing::info!("password reset link for `{alias}` made by `{by}`");
        Ok((format!("{}/#/reset/{token}", self.origin), expires))
    }

    /// Whether `by` is still signed in and an admin. The guard answers before
    /// a change waits for `editing`, and either can end during the wait, so a
    /// change to people or their links asks again once it holds the lock.
    fn still_admin(&self, by: &Actor) -> Result<bool, dit_core::DitError> {
        let team = Team::load(&self.config_dir)?;
        let account = self.sessions().check_now(&by.session, &team);
        Ok(account.is_some_and(|a| a.role.can_admin()))
    }

    /// End the invites and the reset links `alias` made for others. The
    /// caller holds `editing`.
    fn end_made_by(&self, alias: &str) -> Result<(), dit_core::DitError> {
        Invites::load(&self.config_dir)?.end_where(|i| i.by == alias)?;
        Resets::load(&self.config_dir)?.end_where(|r| r.by == alias)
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
        // Signing in, and the links for the first admin, a new person and a
        // forgotten password, are how a person gets a session; they cannot
        // require one.
        if matches!(
            path.as_str(),
            "/api/auth/login" | "/api/auth/setup" | "/api/auth/join" | "/api/auth/reset"
        ) {
            return next.run(req).await;
        }
        let Some(actor) = self.actor(&req) else {
            // `sign_in` tells the page this is a team server wanting a
            // person, not a local one wanting its token.
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "sign in to continue", "sign_in": true })),
            )
                .into_response();
        };
        // What acts on the machine the server runs on is never done from a
        // shared server, whoever asks (ADR 0037).
        if let Some(why) = machine_action(&path, is_write) {
            return refuse(StatusCode::FORBIDDEN, why);
        }
        // Who is on the server, and the links that let people in, are an
        // admin's to see as well as to change.
        if is_people_path(&path) && !actor.role.can_admin() {
            return refuse(StatusCode::FORBIDDEN, "only an admin can see this");
        }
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
            session: id,
        })
    }

    /// Whoever has this is the only one changing the server's people and
    /// links, in this process and in a `dit serve --reset-password` beside it.
    fn edit(
        &self,
    ) -> (
        std::sync::MutexGuard<'_, ()>,
        Option<dit_core::team::EditLock>,
    ) {
        let here = self.editing.lock().unwrap_or_else(PoisonError::into_inner);
        (here, dit_core::team::EditLock::take(&self.config_dir))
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

/// Why `path` is not served by a team server, when it acts on the server's
/// own machine: Morse sending from it (a request into the server's network,
/// aimed by repository content — invariant 11), secrets kept in its files,
/// or a folder on its disk.
fn machine_action(path: &str, is_write: bool) -> Option<&'static str> {
    let local = path
        .strip_prefix("/w/")
        .and_then(|rest| rest.split_once('/'))
        .map_or(path, |(_, rest)| rest);
    let local = local.trim_start_matches('/');
    if local == "api/morse/send" || local.starts_with("api/morse/run/") {
        return Some(
            "a team server never sends a request — prove a scenario from a developer's machine \
             with `dit morse sync <scenario> --env <name>`",
        );
    }
    // An environment holds a person's tokens for a service, in a file on the
    // machine DIT runs on. On a shared server that file is everyone's, and
    // with no sends there is nothing to use it for.
    if is_write && (local.starts_with("api/morse/envs") || local == "api/morse/import/env") {
        return Some(
            "environments and their secrets stay on a developer's machine — a team server keeps none",
        );
    }
    if local == "api/workspaces/add" || local == "api/workspaces/choose-folder" {
        return Some(
            "a team server adds no folder from its own disk — make a workspace by name instead",
        );
    }
    None
}

/// Paths an admin alone may read as well as write: people, invites and the
/// server itself (its deploy key).
fn is_people_path(path: &str) -> bool {
    path.starts_with("/api/people")
        || path.starts_with("/api/invites")
        || path.starts_with("/api/server")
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
        address_key(&headers),
    ];
    if let Some(wait) = gate.held_back(&keys) {
        return too_many_attempts(wait);
    }
    // Argon2 is deliberately slow; keep it off the async workers.
    let worker = gate.clone();
    let checking = alias.clone();
    let signed_in = tokio::task::spawn_blocking(move || {
        let team = Team::load(&worker.config_dir).ok()?;
        let account = team.verify(&checking, &body.password)?;
        // A password replaced while it was being checked opens nothing: the
        // reset has already ended the sessions this one would join.
        let _editing = worker.edit();
        let now = Team::load(&worker.config_dir).ok()?;
        team.same_password(&now, &checking)
            .then(|| signed_in(&worker, account))
    })
    .await
    .ok()
    .flatten();
    let Some(response) = signed_in else {
        gate.record_failure(&keys);
        let from = client_address(&headers);
        // Only a name somebody has: people type passwords into this field.
        match Team::load(&gate.config_dir) {
            Ok(team) if team.get(&alias).is_some() => {
                tracing::warn!("failed sign-in for `{alias}` from {from}");
            }
            Ok(_) => tracing::warn!("failed sign-in for a name nobody has, from {from}"),
            Err(e) => tracing::warn!("nobody can sign in: {e}"),
        }
        // One answer for "no such person" and "wrong password".
        return refuse(
            StatusCode::UNAUTHORIZED,
            "that alias and password do not match",
        );
    };
    gate.forget_failures(&alias);
    response
}

fn address_key(headers: &axum::http::HeaderMap) -> (String, u32) {
    (
        format!("address:{}", client_address(headers)),
        ADDRESS_FAILURES_ALLOWED,
    )
}

fn too_many_attempts(wait: u64) -> Response {
    let mut res = refuse(
        StatusCode::TOO_MANY_REQUESTS,
        "too many attempts — wait a few minutes and try again",
    );
    if let Ok(value) = HeaderValue::from_str(&wait.to_string()) {
        res.headers_mut().insert(header::RETRY_AFTER, value);
    }
    res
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

#[derive(Deserialize)]
pub struct JoinDto {
    token: String,
    alias: String,
    name: String,
    email: String,
    password: String,
}

impl std::fmt::Debug for JoinDto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JoinDto")
            .field("alias", &self.alias)
            .finish_non_exhaustive()
    }
}

/// `POST /api/auth/join`: a person arrives by an invite link, picks their
/// alias and password, and is signed in with the invite's role.
pub async fn join(gate: Option<Arc<TeamGate>>, body: JoinDto) -> Response {
    let Some(gate) = gate else {
        return not_a_team_server();
    };
    let worker = gate.clone();
    let joined = tokio::task::spawn_blocking(move || {
        let _editing = worker.edit();
        let mut team = Team::load(&worker.config_dir)?;
        let mut invites = Invites::load(&worker.config_dir)?;
        // The link first: without a working invite, nothing else is
        // answered — not even whether an alias is taken.
        let Some(role) = invites.peek(&body.token, time_now()) else {
            return Ok(Err(String::new()));
        };
        // Then what the person typed, before the invite is used up, so a
        // taken alias or a short password does not burn the link.
        let alias = body.alias.trim().to_owned();
        if team.get(&alias).is_some() {
            return Ok(Err(format!("`{alias}` is taken — pick another alias")));
        }
        let made = team.add(
            NewAccount {
                alias,
                name: body.name.trim().to_owned(),
                email: body.email.trim().to_owned(),
                role,
            },
            &body.password,
        );
        match made {
            Ok(account) => {
                let account = account.clone();
                invites.take(&body.token, time_now())?;
                Ok(Ok(account))
            }
            Err(e) => Ok(Err(e.to_string())),
        }
    })
    .await;
    match joined {
        Ok(Ok(Ok(account))) => signed_in(&gate, &account),
        Ok(Ok(Err(why))) if why.is_empty() => refuse(
            StatusCode::FORBIDDEN,
            "this invite link is used or expired — ask an admin for a new one",
        ),
        Ok(Ok(Err(why))) => refuse(StatusCode::BAD_REQUEST, &why),
        Ok(Err::<_, dit_core::DitError>(e)) => {
            refuse(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string())
        }
        Err(_) => refuse(StatusCode::INTERNAL_SERVER_ERROR, "joining failed"),
    }
}

/// `POST /api/people/{alias}/reset` (admin): a link for a person who forgot
/// their password, shown this once. The admin never learns the password.
pub async fn create_reset(gate: Option<Arc<TeamGate>>, by: Actor, alias: String) -> Response {
    let Some(gate) = gate else {
        return not_a_team_server();
    };
    let _editing = gate.edit();
    match gate.still_admin(&by) {
        Ok(true) => {}
        Ok(false) => return no_longer_admin(),
        Err(e) => return dit_error(e),
    }
    match gate.new_reset_link(&alias, &by.alias) {
        Ok((url, expires)) => (
            StatusCode::CREATED,
            Json(json!({ "url": url, "alias": alias, "expires": expires })),
        )
            .into_response(),
        Err(e) => dit_error(e),
    }
}

#[derive(Deserialize)]
pub struct ResetDto {
    token: String,
    password: String,
}

// Neither the token nor the password reaches a log.
impl std::fmt::Debug for ResetDto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResetDto").finish_non_exhaustive()
    }
}

/// `POST /api/auth/reset`: a person arrives by a reset link and sets a new
/// password. Every session they had ends, and they are signed in here.
pub async fn reset_password(
    gate: Option<Arc<TeamGate>>,
    headers: axum::http::HeaderMap,
    body: ResetDto,
) -> Response {
    let Some(gate) = gate else {
        return not_a_team_server();
    };
    let keys = [address_key(&headers)];
    if let Some(wait) = gate.held_back(&keys) {
        return too_many_attempts(wait);
    }
    let worker = gate.clone();
    let reset = tokio::task::spawn_blocking(move || {
        let _editing = worker.edit();
        let mut team = Team::load(&worker.config_dir)?;
        let mut resets = Resets::load(&worker.config_dir)?;
        // The link first: a bad one gets one answer, whatever else was sent
        // and whoever it was for.
        let account = resets
            .peek(&body.token, time_now())
            .and_then(|alias| team.get(alias))
            .cloned();
        let Some(account) = account else {
            return Ok(None);
        };
        // Then the password, before the link is used up.
        dit_core::team::check_password(&body.password)?;
        // The new password last: a step that fails leaves the old one, with
        // nobody signed in, never a new one beside sessions that go on.
        worker.sessions().end_all_for(&account.alias)?;
        resets.take(&body.token, time_now())?;
        // A reset is what follows a stolen session: the links that session
        // could have made go too.
        worker.end_made_by(&account.alias)?;
        team.set_password(&account.alias, &body.password)?;
        worker.forget_failures(&account.alias);
        tracing::info!("`{}` set a new password from a reset link", account.alias);
        Ok(Some(signed_in(&worker, &account)))
    })
    .await;
    match reset {
        Ok(Ok(Some(response))) => response,
        Ok(Ok(None)) => {
            gate.record_failure(&keys);
            refuse(
                StatusCode::FORBIDDEN,
                "this reset link is used or expired — ask an admin for a new one",
            )
        }
        Ok(Err(dit_core::DitError::Refuse(why))) => refuse(StatusCode::BAD_REQUEST, &why),
        Ok(Err(e)) => refuse(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
        Err(_) => refuse(
            StatusCode::INTERNAL_SERVER_ERROR,
            "the password was not changed",
        ),
    }
}

fn time_now() -> dit_core::team::Now {
    dit_core::team::now()
}

#[derive(Debug, Deserialize)]
pub struct NewInviteDto {
    role: String,
}

/// `POST /api/invites` (admin): a link, shown this once.
pub async fn create_invite(gate: Option<Arc<TeamGate>>, by: Actor, body: NewInviteDto) -> Response {
    let Some(gate) = gate else {
        return not_a_team_server();
    };
    let Some(role) = Role::parse(&body.role) else {
        return refuse(StatusCode::BAD_REQUEST, "a role is viewer, member or admin");
    };
    let worker = gate.clone();
    let made = tokio::task::spawn_blocking(move || {
        let _editing = worker.edit();
        if !worker.still_admin(&by)? {
            return Ok(None);
        }
        Invites::load(&worker.config_dir)?
            .create(role, &by.alias, time_now())
            .map(Some)
    })
    .await;
    match made {
        Ok(Ok(None)) => no_longer_admin(),
        Ok(Ok(Some((token, invite)))) => (
            StatusCode::CREATED,
            Json(json!({
                "url": format!("{}/#/join/{token}", gate.origin),
                "id": invite.id,
                "role": invite.role.as_str(),
                "expires": invite.expires,
            })),
        )
            .into_response(),
        Ok(Err::<_, dit_core::DitError>(e)) => {
            refuse(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string())
        }
        Err(_) => refuse(StatusCode::INTERNAL_SERVER_ERROR, "the invite was not made"),
    }
}

/// `GET /api/invites` (admin): the open ones, without their links.
pub async fn list_invites(gate: Option<Arc<TeamGate>>) -> Response {
    let Some(gate) = gate else {
        return not_a_team_server();
    };
    match Invites::load(&gate.config_dir) {
        Ok(invites) => Json(
            invites
                .list(time_now())
                .into_iter()
                .map(|i| json!({ "id": i.id, "role": i.role.as_str(), "by": i.by, "expires": i.expires }))
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(e) => refuse(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

/// `DELETE /api/invites/{id}` (admin).
pub async fn revoke_invite(gate: Option<Arc<TeamGate>>, id: String) -> Response {
    let Some(gate) = gate else {
        return not_a_team_server();
    };
    let _editing = gate.edit();
    match Invites::load(&gate.config_dir).and_then(|mut i| i.revoke(&id)) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => dit_error(e),
    }
}

/// `GET /api/people` (admin): everyone on the server.
pub async fn list_people(gate: Option<Arc<TeamGate>>) -> Response {
    let Some(gate) = gate else {
        return not_a_team_server();
    };
    match Team::load(&gate.config_dir) {
        Ok(team) => Json(
            team.accounts()
                .into_iter()
                .map(|a| {
                    json!({
                        "alias": a.alias,
                        "name": a.name,
                        "email": a.email,
                        "role": a.role.as_str(),
                        "created": a.created,
                    })
                })
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(e) => dit_error(e),
    }
}

#[derive(Debug, Deserialize)]
pub struct RoleDto {
    role: String,
}

/// `PATCH /api/people/{alias}` (admin): a new role, applied to their open
/// sessions at once.
pub async fn set_role(
    gate: Option<Arc<TeamGate>>,
    by: Actor,
    alias: String,
    body: RoleDto,
) -> Response {
    let Some(gate) = gate else {
        return not_a_team_server();
    };
    let Some(role) = Role::parse(&body.role) else {
        return refuse(StatusCode::BAD_REQUEST, "a role is viewer, member or admin");
    };
    let _editing = gate.edit();
    match gate.still_admin(&by) {
        Ok(true) => {}
        Ok(false) => return no_longer_admin(),
        Err(e) => return dit_error(e),
    }
    let changed = Team::load(&gate.config_dir).and_then(|mut t| {
        t.set_role(&alias, role)?;
        if role.can_admin() {
            return Ok(());
        }
        // No longer an admin: no way back in, and no key to an account.
        gate.end_made_by(&alias)
    });
    match changed {
        Ok(()) => Json(json!({ "alias": alias, "role": role.as_str() })).into_response(),
        Err(e) => dit_error(e),
    }
}

/// `DELETE /api/people/{alias}` (admin): off the server, signed out now.
/// Their commits keep their name.
pub async fn remove_person(gate: Option<Arc<TeamGate>>, by: Actor, alias: String) -> Response {
    let Some(gate) = gate else {
        return not_a_team_server();
    };
    let _editing = gate.edit();
    match gate.still_admin(&by) {
        Ok(true) => {}
        Ok(false) => return no_longer_admin(),
        Err(e) => return dit_error(e),
    }
    let removed = Team::load(&gate.config_dir).and_then(|mut t| {
        t.remove(&alias)?;
        let _ = gate.sessions().end_all_for(&alias);
        gate.end_made_by(&alias)?;
        // A link for them must not open the next account with this alias.
        Resets::load(&gate.config_dir)?.end_where(|r| r.alias == alias)
    });
    match removed {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => dit_error(e),
    }
}

/// The answer to a change whose maker stopped being an admin while it waited.
fn no_longer_admin() -> Response {
    refuse(StatusCode::FORBIDDEN, "only an admin can change this")
}

/// A facade error as a response: refusals are conflicts the page shows,
/// a missing person or invite is a 404.
fn dit_error(e: dit_core::DitError) -> Response {
    match e {
        dit_core::DitError::Refuse(why) => refuse(StatusCode::CONFLICT, &why),
        dit_core::DitError::Missing(what) => refuse(StatusCode::NOT_FOUND, &format!("no {what}")),
        other => refuse(StatusCode::INTERNAL_SERVER_ERROR, &other.to_string()),
    }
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

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    /// A server with the admins `farid` and `boss` and the member `dina`.
    fn gate(config: &Path) -> Arc<TeamGate> {
        let mut team = Team::load(config).unwrap();
        for (alias, role) in [
            ("farid", Role::Admin),
            ("boss", Role::Admin),
            ("dina", Role::Member),
        ] {
            team.add(
                NewAccount {
                    alias: alias.into(),
                    name: alias.into(),
                    email: format!("{alias}@example.com"),
                    role,
                },
                "a password for them",
            )
            .unwrap();
        }
        TeamGate::open("https://dit.example.com", config).unwrap()
    }

    /// `alias` as the guard lets them through, on a new session.
    fn let_through(gate: &TeamGate, alias: &str) -> Actor {
        let id = gate.sessions().start_now(alias).unwrap();
        let req = Request::builder()
            .header(header::COOKIE, format!("{SESSION_COOKIE}={id}"))
            .body(Body::empty())
            .unwrap();
        gate.actor(&req).unwrap()
    }

    /// The guard answers before a change waits its turn. An admin who was
    /// removed or lost the role while waiting, or whose sessions ended with
    /// a password reset, changes nothing when the turn comes.
    #[tokio::test]
    async fn a_change_that_waited_is_refused_when_its_maker_is_no_longer_an_admin() {
        for ended in ["removed", "demoted", "signed out"] {
            let tmp = tempfile::tempdir().unwrap();
            let gate = gate(tmp.path());
            let boss = let_through(&gate, "boss");
            let mut team = Team::load(tmp.path()).unwrap();
            match ended {
                "removed" => team.remove("boss").unwrap(),
                "demoted" => team.set_role("boss", Role::Member).unwrap(),
                _ => gate.sessions().end_all_for("boss").unwrap(),
            }

            let some = || Some(gate.clone());
            let role = |role: &str| RoleDto { role: role.into() };
            let invite = NewInviteDto {
                role: "admin".into(),
            };
            for answer in [
                create_reset(some(), boss.clone(), "farid".into()).await,
                create_invite(some(), boss.clone(), invite).await,
                set_role(some(), boss.clone(), "dina".into(), role("admin")).await,
                remove_person(some(), boss.clone(), "dina".into()).await,
            ] {
                assert_eq!(answer.status(), StatusCode::FORBIDDEN, "{ended}");
            }

            assert!(!tmp.path().join(dit_core::team::RESETS_FILE).exists());
            assert!(!tmp.path().join(dit_core::team::INVITES_FILE).exists());
            let team = Team::load(tmp.path()).unwrap();
            assert_eq!(team.get("dina").unwrap().role, Role::Member);
        }
    }

    /// `dit serve --reset-password` is another process on the same files. Two
    /// gates share nothing in memory, as two processes do.
    #[test]
    fn two_processes_making_links_at_once_keep_each_others() {
        let tmp = tempfile::tempdir().unwrap();
        let running = gate(tmp.path());
        let terminal = TeamGate::open("https://dit.example.com", tmp.path()).unwrap();
        let token = |gate: &TeamGate, alias: &str| {
            let url = gate.operator_reset_link(alias).unwrap();
            url.rsplit('/').next().unwrap().to_owned()
        };
        let start = std::sync::Barrier::new(2);
        for _ in 0..30 {
            let (a, b) = std::thread::scope(|s| {
                let other = s.spawn(|| {
                    start.wait();
                    token(&terminal, "boss")
                });
                start.wait();
                (token(&running, "dina"), other.join().unwrap())
            });
            let open = Resets::load(tmp.path()).unwrap();
            assert_eq!(open.peek(&a, time_now()), Some("dina"));
            assert_eq!(open.peek(&b, time_now()), Some("boss"));
        }
    }

    #[tokio::test]
    async fn an_admin_s_own_change_goes_through() {
        let tmp = tempfile::tempdir().unwrap();
        let gate = gate(tmp.path());
        let farid = let_through(&gate, "farid");
        let made = create_reset(Some(gate.clone()), farid.clone(), "dina".into()).await;
        assert_eq!(made.status(), StatusCode::CREATED);
        assert!(!format!("{farid:?}").contains(&farid.session));
    }
}
