//! A team server's guards (ADR 0037): only its public host, a session
//! cookie instead of the local token, writes and the live socket only from
//! its own origin, and sign-in that does not tell an attacker anything.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use axum::body::Body;
use axum::http::{Request, StatusCode};
use dit_core::team::{NewAccount, Role, Team};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

const PUBLIC: &str = "https://dit.example.com";
const HOST: &str = "dit.example.com";

struct Fixture {
    app: axum::Router,
    _tmp: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let config = tmp.path().join("config");
    let root = tmp.path().join("srv");
    let exe = std::env::current_exe().unwrap();
    let mut registry = dit_core::Registry::load(&config).unwrap();
    registry.create("acme", &root, &exe).unwrap();
    let mut team = Team::load(&config).unwrap();
    for (alias, role, password) in [
        ("farid", Role::Admin, "correct horse battery"),
        ("dina", Role::Member, "dina's own password"),
        ("vera", Role::Viewer, "vera only looks around"),
    ] {
        team.add(
            NewAccount {
                alias: alias.into(),
                name: alias.into(),
                email: format!("{alias}@example.com"),
                role,
            },
            password,
        )
        .unwrap();
    }
    let gate = dit_server::TeamGate::open(PUBLIC, &config).unwrap();
    let hub = dit_server::Hub::new(dit_server::HubOptions {
        token: "local-token".into(),
        bind_host: "127.0.0.1".into(),
        me: None,
        config_dir: config,
        workspace_root: root,
        driver: exe,
        live_updates: false,
        folder_chooser: None,
        team: Some(gate),
        ssh_home: tmp.path().join("home"),
    });
    Fixture {
        app: dit_server::hub_app(hub),
        _tmp: tmp,
    }
}

#[derive(Default)]
struct Call<'a> {
    host: Option<&'a str>,
    cookie: Option<&'a str>,
    origin: Option<&'a str>,
    fetch_site: Option<&'a str>,
    bearer: Option<&'a str>,
    body: Option<Value>,
}

async fn call(
    app: &axum::Router,
    method: &str,
    uri: &str,
    c: Call<'_>,
) -> (StatusCode, axum::http::HeaderMap, Value) {
    let mut b = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", c.host.unwrap_or(HOST));
    if let Some(id) = c.cookie {
        b = b.header("cookie", format!("theme=dark; __Host-dit_session={id}"));
    }
    if let Some(origin) = c.origin {
        b = b.header("origin", origin);
    }
    if let Some(site) = c.fetch_site {
        b = b.header("sec-fetch-site", site);
    }
    if let Some(token) = c.bearer {
        b = b.header("authorization", format!("Bearer {token}"));
    }
    let req = match c.body {
        Some(json) => b
            .header("content-type", "application/json")
            .body(Body::from(json.to_string()))
            .unwrap(),
        None => b.body(Body::empty()).unwrap(),
    };
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        headers,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// Sign in and return the session id from the cookie the server set.
async fn sign_in(app: &axum::Router, alias: &str, password: &str) -> String {
    let (status, headers, body) = call(
        app,
        "POST",
        "/api/auth/login",
        Call {
            origin: Some(PUBLIC),
            body: Some(json!({ "alias": alias, "password": password })),
            ..Call::default()
        },
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let cookie = headers
        .get("set-cookie")
        .expect("a session cookie")
        .to_str()
        .unwrap()
        .to_owned();
    cookie
        .strip_prefix("__Host-dit_session=")
        .and_then(|rest| rest.split(';').next())
        .expect("the session cookie")
        .to_owned()
}

#[tokio::test]
async fn a_team_server_answers_only_to_its_public_host() {
    let f = fixture();
    for host in [
        "localhost:7700",
        "127.0.0.1:7700",
        "10.0.0.5",
        "evil.example",
    ] {
        let (status, _, _) = call(
            &f.app,
            "GET",
            "/api/workspaces",
            Call {
                host: Some(host),
                ..Call::default()
            },
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{host}");
    }
    let (status, _, _) = call(&f.app, "GET", "/api/workspaces", Call::default()).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "the right host, but nobody signed in"
    );
}

#[tokio::test]
async fn without_a_session_there_is_no_api_and_the_local_token_is_no_way_in() {
    let f = fixture();
    for uri in ["/api/workspaces", "/w/acme/api/status", "/api/auth/me"] {
        let (status, _, _) = call(&f.app, "GET", uri, Call::default()).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
        let (status, _, _) = call(
            &f.app,
            "GET",
            uri,
            Call {
                bearer: Some("local-token"),
                ..Call::default()
            },
        )
        .await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "{uri} with the local token"
        );
    }
    let (status, _, _) = call(
        &f.app,
        "GET",
        "/w/acme/api/status",
        Call {
            cookie: Some("forged"),
            ..Call::default()
        },
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn signing_in_sets_a_private_cookie_that_opens_the_api() {
    let f = fixture();
    let (status, headers, _) = call(
        &f.app,
        "POST",
        "/api/auth/login",
        Call {
            origin: Some(PUBLIC),
            body: Some(json!({ "alias": "dina", "password": "dina's own password" })),
            ..Call::default()
        },
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let cookie = headers.get("set-cookie").unwrap().to_str().unwrap();
    for part in [
        "__Host-dit_session=",
        "Path=/",
        "HttpOnly",
        "Secure",
        "SameSite=Strict",
    ] {
        assert!(cookie.contains(part), "{part} in {cookie}");
    }
    assert!(
        !cookie.contains("Domain="),
        "a __Host- cookie names no domain"
    );

    let id = sign_in(&f.app, "dina", "dina's own password").await;
    let (status, _, me) = call(
        &f.app,
        "GET",
        "/api/auth/me",
        Call {
            cookie: Some(&id),
            ..Call::default()
        },
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["alias"], "dina");
    assert_eq!(me["role"], "member");
    let (status, _, _) = call(
        &f.app,
        "GET",
        "/w/acme/api/status",
        Call {
            cookie: Some(&id),
            ..Call::default()
        },
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn a_wrong_password_and_an_unknown_person_look_the_same() {
    let f = fixture();
    let attempt = |alias: &'static str, password: &'static str| {
        let app = f.app.clone();
        async move {
            call(
                &app,
                "POST",
                "/api/auth/login",
                Call {
                    origin: Some(PUBLIC),
                    body: Some(json!({ "alias": alias, "password": password })),
                    ..Call::default()
                },
            )
            .await
        }
    };
    let (wrong, wrong_headers, wrong_body) = attempt("dina", "not her password").await;
    let (nobody, _, nobody_body) = attempt("ghost", "not her password").await;
    assert_eq!(wrong, StatusCode::UNAUTHORIZED);
    assert_eq!(nobody, StatusCode::UNAUTHORIZED);
    assert_eq!(wrong_body, nobody_body);
    assert!(wrong_headers.get("set-cookie").is_none());
}

#[tokio::test]
async fn repeated_failures_hold_an_alias_back_even_from_its_right_password() {
    let f = fixture();
    for _ in 0..dit_server::LOGIN_FAILURES_ALLOWED {
        let (status, _, _) = call(
            &f.app,
            "POST",
            "/api/auth/login",
            Call {
                origin: Some(PUBLIC),
                body: Some(json!({ "alias": "dina", "password": "guess guess guess" })),
                ..Call::default()
            },
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    let (status, headers, _) = call(
        &f.app,
        "POST",
        "/api/auth/login",
        Call {
            origin: Some(PUBLIC),
            body: Some(json!({ "alias": "dina", "password": "dina's own password" })),
            ..Call::default()
        },
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert!(headers.get("retry-after").is_some());
    // Somebody else is not held back by dina's attacker.
    sign_in(&f.app, "farid", "correct horse battery").await;
}

#[tokio::test]
async fn writes_and_the_live_socket_come_only_from_the_public_origin() {
    let f = fixture();
    let id = sign_in(&f.app, "dina", "dina's own password").await;
    let new_issue = || Some(json!({ "title": "From the browser", "type": "task" }));

    // A page on another site, riding the cookie.
    let (status, _, _) = call(
        &f.app,
        "POST",
        "/w/acme/api/issues",
        Call {
            cookie: Some(&id),
            origin: Some("https://evil.example"),
            body: new_issue(),
            ..Call::default()
        },
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // No origin information at all is not trusted for a write either.
    let (status, _, _) = call(
        &f.app,
        "POST",
        "/w/acme/api/issues",
        Call {
            cookie: Some(&id),
            body: new_issue(),
            ..Call::default()
        },
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Sign-in itself is a write: a foreign page cannot log a victim in.
    let (status, _, _) = call(
        &f.app,
        "POST",
        "/api/auth/login",
        Call {
            origin: Some("https://evil.example"),
            body: Some(json!({ "alias": "dina", "password": "dina's own password" })),
            ..Call::default()
        },
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // The page itself: by Origin, or by Sec-Fetch-Site when Origin is absent.
    let (status, _, _) = call(
        &f.app,
        "POST",
        "/w/acme/api/issues",
        Call {
            cookie: Some(&id),
            origin: Some(PUBLIC),
            body: new_issue(),
            ..Call::default()
        },
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _, _) = call(
        &f.app,
        "POST",
        "/w/acme/api/issues",
        Call {
            cookie: Some(&id),
            fetch_site: Some("same-origin"),
            body: new_issue(),
            ..Call::default()
        },
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    // The live socket carries the cookie too: a foreign page must not open it.
    let (status, _, _) = call(
        &f.app,
        "GET",
        "/w/acme/api/events",
        Call {
            cookie: Some(&id),
            origin: Some("https://evil.example"),
            ..Call::default()
        },
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn signing_out_ends_the_session() {
    let f = fixture();
    let id = sign_in(&f.app, "dina", "dina's own password").await;
    let (status, headers, _) = call(
        &f.app,
        "POST",
        "/api/auth/logout",
        Call {
            cookie: Some(&id),
            origin: Some(PUBLIC),
            ..Call::default()
        },
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let cleared = headers.get("set-cookie").unwrap().to_str().unwrap();
    assert!(cleared.contains("Max-Age=0"), "{cleared}");
    let (status, _, _) = call(
        &f.app,
        "GET",
        "/api/auth/me",
        Call {
            cookie: Some(&id),
            ..Call::default()
        },
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[test]
fn the_public_url_is_https_unless_it_is_this_machine() {
    let tmp = tempfile::tempdir().unwrap();
    for bad in [
        "http://dit.example.com",
        "dit.example.com",
        "ftp://x",
        "https://",
    ] {
        assert!(
            dit_server::TeamGate::open(bad, tmp.path()).is_err(),
            "{bad}"
        );
    }
    for good in [
        "https://dit.example.com",
        "https://dit.example.com:8443/",
        "http://localhost:7700",
        "http://127.0.0.1:7700",
    ] {
        assert!(
            dit_server::TeamGate::open(good, tmp.path()).is_ok(),
            "{good}"
        );
    }
}

// -- roles and attribution ---------------------------------------------------------

/// A write as the page makes it: the session cookie and the public origin.
async fn write(
    app: &axum::Router,
    method: &str,
    uri: &str,
    id: &str,
    body: Value,
) -> (StatusCode, Value) {
    let (status, _, value) = call(
        app,
        method,
        uri,
        Call {
            cookie: Some(id),
            origin: Some(PUBLIC),
            body: Some(body),
            ..Call::default()
        },
    )
    .await;
    (status, value)
}

#[tokio::test]
async fn a_viewer_reads_everything_and_changes_nothing() {
    let f = fixture();
    let vera = sign_in(&f.app, "vera", "vera only looks around").await;
    let (status, _, _) = call(
        &f.app,
        "GET",
        "/w/acme/api/issues",
        Call {
            cookie: Some(&vera),
            ..Call::default()
        },
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    for (method, uri, body) in [
        (
            "POST",
            "/w/acme/api/issues",
            json!({ "title": "x", "type": "task" }),
        ),
        (
            "PUT",
            "/w/acme/api/settings",
            json!({ "numbering": "local" }),
        ),
        ("POST", "/api/workspaces", json!({ "name": "beta" })),
    ] {
        let (status, _) = write(&f.app, method, uri, &vera, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}");
    }
    // Signing out is not a change to anything.
    let (status, _) = write(&f.app, "POST", "/api/auth/logout", &vera, json!({})).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn settings_and_workspaces_are_an_admins_and_issues_a_members() {
    let f = fixture();
    let dina = sign_in(&f.app, "dina", "dina's own password").await;
    let farid = sign_in(&f.app, "farid", "correct horse battery").await;

    let (status, _) = write(
        &f.app,
        "PUT",
        "/w/acme/api/settings",
        &dina,
        json!({ "numbering": "local" }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = write(
        &f.app,
        "POST",
        "/api/workspaces",
        &dina,
        json!({ "name": "beta" }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = write(
        &f.app,
        "POST",
        "/w/acme/api/issues",
        &dina,
        json!({ "title": "Hers", "type": "task" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, value) = write(
        &f.app,
        "PUT",
        "/w/acme/api/settings",
        &farid,
        json!({ "numbering": "local" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
}

#[tokio::test]
async fn every_write_is_in_the_name_of_whoever_is_signed_in() {
    let f = fixture();
    let dina = sign_in(&f.app, "dina", "dina's own password").await;
    let farid = sign_in(&f.app, "farid", "correct horse battery").await;

    let (status, issue) = write(
        &f.app,
        "POST",
        "/w/acme/api/issues",
        &dina,
        json!({ "title": "Login page", "type": "task" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{issue}");
    assert_eq!(issue["reporter"], "dina", "{issue}");

    let id = issue["id"].as_str().unwrap();
    let (status, comment) = write(
        &f.app,
        "POST",
        &format!("/w/acme/api/issues/{id}/comments"),
        &farid,
        json!({ "body": "Looks good." }),
    )
    .await;
    assert!(status.is_success(), "{status} {comment}");
    assert_eq!(comment["author"], "farid", "{comment}");

    // On a team server the alias is the account; the settings panel cannot
    // rename the person writing.
    let (status, _) = write(
        &f.app,
        "PUT",
        "/w/acme/api/settings",
        &farid,
        json!({ "me": "dina" }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

// -- the first admin ---------------------------------------------------------------

/// A server with a workspace and nobody on it yet.
fn empty_fixture() -> (
    axum::Router,
    std::sync::Arc<dit_server::TeamGate>,
    tempfile::TempDir,
) {
    let tmp = tempfile::tempdir().unwrap();
    let config = tmp.path().join("config");
    let root = tmp.path().join("srv");
    let exe = std::env::current_exe().unwrap();
    dit_core::Registry::load(&config)
        .unwrap()
        .create("acme", &root, &exe)
        .unwrap();
    let gate = dit_server::TeamGate::open(PUBLIC, &config).unwrap();
    let hub = dit_server::Hub::new(dit_server::HubOptions {
        token: "local-token".into(),
        bind_host: "127.0.0.1".into(),
        me: None,
        config_dir: config,
        workspace_root: root,
        driver: exe,
        live_updates: false,
        folder_chooser: None,
        team: Some(gate.clone()),
        ssh_home: tmp.path().join("home"),
    });
    (dit_server::hub_app(hub), gate, tmp)
}

fn setup_body(token: &str) -> Value {
    json!({
        "token": token,
        "alias": "farid",
        "name": "Farid",
        "email": "farid@example.com",
        "password": "correct horse battery",
    })
}

#[tokio::test]
async fn the_setup_link_makes_the_first_admin_once() {
    let (app, gate, _tmp) = empty_fixture();
    let token = gate.issue_setup_token().unwrap();

    let (status, _, _) = call(
        &app,
        "POST",
        "/api/auth/setup",
        Call {
            origin: Some(PUBLIC),
            body: Some(setup_body("not-the-token")),
            ..Call::default()
        },
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, headers, body) = call(
        &app,
        "POST",
        "/api/auth/setup",
        Call {
            origin: Some(PUBLIC),
            body: Some(setup_body(&token)),
            ..Call::default()
        },
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["role"], "admin");
    let cookie = headers.get("set-cookie").unwrap().to_str().unwrap();
    assert!(cookie.starts_with("__Host-dit_session="), "{cookie}");

    // Used up, and the server now has people: no second admin by link.
    let (status, _, _) = call(
        &app,
        "POST",
        "/api/auth/setup",
        Call {
            origin: Some(PUBLIC),
            body: Some(setup_body(&token)),
            ..Call::default()
        },
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(gate.issue_setup_token().is_err(), "people exist already");
}

#[tokio::test]
async fn a_setup_link_from_another_site_is_refused() {
    let (app, gate, _tmp) = empty_fixture();
    let token = gate.issue_setup_token().unwrap();
    let (status, _, _) = call(
        &app,
        "POST",
        "/api/auth/setup",
        Call {
            origin: Some("https://evil.example"),
            body: Some(setup_body(&token)),
            ..Call::default()
        },
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

// -- invites and people ------------------------------------------------------------

async fn get_as(app: &axum::Router, uri: &str, id: &str) -> (StatusCode, Value) {
    let (status, _, body) = call(
        app,
        "GET",
        uri,
        Call {
            cookie: Some(id),
            ..Call::default()
        },
    )
    .await;
    (status, body)
}

#[tokio::test]
async fn an_invited_person_joins_with_the_role_the_invite_was_made_for() {
    let f = fixture();
    let farid = sign_in(&f.app, "farid", "correct horse battery").await;
    let (status, invite) = write(
        &f.app,
        "POST",
        "/api/invites",
        &farid,
        json!({ "role": "viewer" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{invite}");
    let url = invite["url"].as_str().unwrap();
    assert!(url.starts_with(&format!("{PUBLIC}/#/join/")), "{url}");
    let token = url.rsplit('/').next().unwrap().to_owned();
    let (_, listed) = get_as(&f.app, "/api/invites", &farid).await;
    assert_eq!(listed.as_array().unwrap().len(), 1, "{listed}");
    assert!(
        !listed.to_string().contains(&token),
        "a listing never shows the link again"
    );

    let join = |token: String| json!({ "token": token, "alias": "budi", "name": "Budi", "email": "budi@example.com", "password": "budi's new password" });
    let (status, headers, body) = call(
        &f.app,
        "POST",
        "/api/auth/join",
        Call {
            origin: Some(PUBLIC),
            body: Some(join(token.clone())),
            ..Call::default()
        },
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["role"], "viewer");
    assert!(headers.get("set-cookie").is_some());
    let (_, listed) = get_as(&f.app, "/api/invites", &farid).await;
    assert!(listed.as_array().unwrap().is_empty());

    let (status, _, _) = call(
        &f.app,
        "POST",
        "/api/auth/join",
        Call {
            origin: Some(PUBLIC),
            body: Some(join(token)),
            ..Call::default()
        },
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "an invite works once");
}

#[tokio::test]
async fn only_an_admin_sees_or_makes_invites_and_sees_the_people() {
    let f = fixture();
    let dina = sign_in(&f.app, "dina", "dina's own password").await;
    for uri in ["/api/invites", "/api/people"] {
        let (status, _) = get_as(&f.app, uri, &dina).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
    }
    let (status, _) = write(
        &f.app,
        "POST",
        "/api/invites",
        &dina,
        json!({ "role": "admin" }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn an_admin_changes_roles_and_removes_people_at_once() {
    let f = fixture();
    let farid = sign_in(&f.app, "farid", "correct horse battery").await;
    let dina = sign_in(&f.app, "dina", "dina's own password").await;

    let (status, people) = get_as(&f.app, "/api/people", &farid).await;
    assert_eq!(status, StatusCode::OK);
    let aliases: Vec<_> = people
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["alias"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(aliases, ["farid", "dina", "vera"]);
    assert!(people.to_string().contains("dina@example.com"));
    assert!(
        !people.to_string().contains("argon2"),
        "no hash on the wire"
    );

    let (status, _) = write(
        &f.app,
        "PATCH",
        "/api/people/dina",
        &farid,
        json!({ "role": "viewer" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, me) = get_as(&f.app, "/api/auth/me", &dina).await;
    assert_eq!(me["role"], "viewer", "her open session follows the change");

    let (status, _) = write(&f.app, "DELETE", "/api/people/dina", &farid, json!({})).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = get_as(&f.app, "/api/auth/me", &dina).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "removed means signed out");

    let (status, body) = write(&f.app, "DELETE", "/api/people/farid", &farid, json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT, "the last admin stays: {body}");
}

#[tokio::test]
async fn an_unsigned_request_tells_the_page_to_sign_in() {
    let f = fixture();
    let (status, _, body) = call(&f.app, "GET", "/w/acme/api/status", Call::default()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["sign_in"], true, "{body}");
}

// -- what a shared server does not do --------------------------------------------

/// Run git in `dir` for a fixture; the server's own crates never do.
fn git(dir: &std::path::Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A git repository with one commit, in `dir`.
fn repo_with(dir: &std::path::Path, file: &str, text: &str) {
    std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
    std::fs::write(dir.join(file), text).unwrap();
    git(dir, &["init", "-q", "-b", "main"]);
    git(dir, &["config", "user.name", "Ops"]);
    git(dir, &["config", "user.email", "ops@test.local"]);
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", "not the team's"]);
}

#[tokio::test]
async fn morse_never_sends_from_a_team_server() {
    let f = fixture();
    let dina = sign_in(&f.app, "dina", "dina's own password").await;
    // Something listening where a scenario could point: it must hear nothing.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let target = format!("http://127.0.0.1:{port}");

    let (status, body) = write(
        &f.app,
        "POST",
        "/w/acme/api/morse/send",
        &dina,
        json!({ "operation": "x/y", "server": target, "path": "/latest/meta-data" }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(
        body["error"].as_str().unwrap().contains("dit morse sync"),
        "{body}"
    );
    let (status, _) = write(
        &f.app,
        "POST",
        "/w/acme/api/morse/run/register",
        &dina,
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(
        matches!(listener.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock),
        "the server opened a connection"
    );
}

#[tokio::test]
async fn a_team_server_adds_no_folder_from_its_own_disk() {
    let f = fixture();
    let farid = sign_in(&f.app, "farid", "correct horse battery").await;
    let elsewhere = f._tmp.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    for (uri, body) in [
        (
            "/api/workspaces/add",
            json!({ "path": elsewhere.display().to_string() }),
        ),
        ("/api/workspaces/choose-folder", json!({})),
        (
            "/api/workspaces",
            json!({ "name": "beta", "at": elsewhere.display().to_string() }),
        ),
    ] {
        let (status, body) = write(&f.app, "POST", uri, &farid, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}: {body}");
    }
    let (status, body) = write(
        &f.app,
        "POST",
        "/api/workspaces",
        &farid,
        json!({ "name": "beta" }),
    )
    .await;
    assert!(
        status.is_success(),
        "a workspace by name, under the server's root: {status} {body}"
    );
}

#[tokio::test]
async fn a_team_server_reads_no_checkout_its_workspace_links_to() {
    let f = fixture();
    // Another git repository on the server's disk, and a commit in the
    // workspace pointing its code map there.
    let other = f._tmp.path().join("server-secret");
    repo_with(&other, "src/secret.ts", "export const KEY = 1;\n");
    let acme = f._tmp.path().join("srv/acme");
    let config = std::fs::read_to_string(acme.join(".dit/config.yaml")).unwrap();
    std::fs::write(
        acme.join(".dit/config.yaml"),
        format!(
            "{config}repos:\n  - {{ name: other, remote: \"{}\" }}\ncode:\n  - {{ id: other, repo: other }}\n",
            other.display()
        ),
    )
    .unwrap();
    git(&acme, &["add", "."]);
    git(&acme, &["commit", "-q", "-m", "link a checkout"]);

    let dina = sign_in(&f.app, "dina", "dina's own password").await;
    let (status, roots) = get_as(&f.app, "/w/acme/api/code", &dina).await;
    assert_eq!(status, StatusCode::OK, "{roots}");
    assert!(roots.to_string().contains("team server"), "{roots}");
    let (_, overview) = get_as(
        &f.app,
        "/w/acme/api/code/overview?root=other&folder=",
        &dina,
    )
    .await;
    assert!(!overview.to_string().contains("secret"), "{overview}");
}

#[tokio::test]
async fn a_plain_repository_on_the_list_does_not_open_on_a_team_server() {
    let f = fixture();
    let plain = f._tmp.path().join("plain");
    repo_with(&plain, "app.ts", "export const x = 1;\n");
    dit_core::Registry::load(&f._tmp.path().join("config"))
        .unwrap()
        .add(Some("plain"), &plain, false)
        .unwrap();

    let dina = sign_in(&f.app, "dina", "dina's own password").await;
    let (status, body) = get_as(&f.app, "/w/plain/api/status", &dina).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

#[tokio::test]
async fn a_team_server_keeps_no_one_s_environment_secrets() {
    let f = fixture();
    let dina = sign_in(&f.app, "dina", "dina's own password").await;
    let (status, _) = get_as(&f.app, "/w/acme/api/morse/envs", &dina).await;
    assert_eq!(status, StatusCode::OK, "reading what is there is fine");
    for (method, uri, body) in [
        (
            "PUT",
            "/w/acme/api/morse/envs/staging",
            json!({ "server": "https://staging.example", "vars": { "TOKEN": "s3cret" } }),
        ),
        (
            "PATCH",
            "/w/acme/api/morse/envs/staging",
            json!({ "to": "stage" }),
        ),
        ("DELETE", "/w/acme/api/morse/envs/staging", json!({})),
        (
            "POST",
            "/w/acme/api/morse/import/env",
            json!({ "text": "{}" }),
        ),
    ] {
        let (status, body) = write(&f.app, method, uri, &dina, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}: {body}");
        assert!(
            body["error"]
                .as_str()
                .unwrap()
                .contains("developer's machine"),
            "{body}"
        );
    }
}

// -- workspaces from the forge -------------------------------------------------------

#[tokio::test]
async fn only_an_admin_adds_a_workspace_and_only_from_a_forge_address() {
    let f = fixture();
    let dina = sign_in(&f.app, "dina", "dina's own password").await;
    let farid = sign_in(&f.app, "farid", "correct horse battery").await;
    let (status, _) = write(
        &f.app,
        "POST",
        "/api/workspaces/clone",
        &dina,
        json!({ "name": "plan", "url": "git@github.com:acme/plan.git" }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    for url in [
        "ext::sh -c touch% /tmp/pwned",
        "file:///etc",
        "https://user:token@github.com/acme/plan.git",
    ] {
        let (status, body) = write(
            &f.app,
            "POST",
            "/api/workspaces/clone",
            &farid,
            json!({ "name": "plan", "url": url }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{url}: {body}");
        assert!(
            body["error"].as_str().unwrap().contains("git@host"),
            "{body}"
        );
    }
    assert!(
        !f._tmp.path().join("srv/plan").exists(),
        "nothing was cloned"
    );
}

/// Unix-only: it runs `ssh-keygen`, and a team server is a Linux machine.
#[cfg(unix)]
#[tokio::test]
async fn the_server_key_is_an_admins_to_see_and_made_once() {
    let f = fixture();
    let dina = sign_in(&f.app, "dina", "dina's own password").await;
    let farid = sign_in(&f.app, "farid", "correct horse battery").await;
    let (status, _) = get_as(&f.app, "/api/server/key", &dina).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, key) = get_as(&f.app, "/api/server/key", &farid).await;
    assert_eq!(status, StatusCode::OK, "{key}");
    let public = key["public_key"].as_str().unwrap().to_owned();
    assert!(public.starts_with("ssh-ed25519 "), "{public}");
    assert!(
        f._tmp.path().join("home/.ssh/id_ed25519").exists(),
        "made in the server's home"
    );
    let (_, again) = get_as(&f.app, "/api/server/key", &farid).await;
    assert_eq!(again["public_key"], public.as_str());
}

#[tokio::test]
async fn a_held_up_sync_is_on_the_workspace_list_for_an_admin_to_see() {
    let f = fixture();
    let farid = sign_in(&f.app, "farid", "correct horse battery").await;
    let cache = f._tmp.path().join("srv/acme/.dit-cache");
    std::fs::create_dir_all(&cache).unwrap();
    std::fs::write(
        cache.join("sync.json"),
        r#"{"pid": 1, "at": 1760000000, "state": "dirty tree", "detail": "uncommitted changes (notes.tmp)"}"#,
    )
    .unwrap();
    let (status, list) = get_as(&f.app, "/api/workspaces", &farid).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let acme = &list["workspaces"][0];
    assert_eq!(acme["sync"]["state"], "dirty tree", "{list}");
    assert_eq!(acme["sync"]["needs_attention"], true, "{list}");
}

// -- who git says made a change ----------------------------------------------------

/// The newest commit of the `acme` workspace, in `format`.
fn last_commit(f: &Fixture, format: &str) -> String {
    let out = std::process::Command::new("git")
        .args(["log", "-1", &format!("--format={format}")])
        .current_dir(f._tmp.path().join("srv/acme"))
        .output()
        .unwrap();
    assert!(out.status.success());
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn add_person(f: &Fixture, alias: &str, name: &str, email: &str, role: Role) {
    Team::load(&f._tmp.path().join("config"))
        .unwrap()
        .add(
            NewAccount {
                alias: alias.into(),
                name: name.into(),
                email: email.into(),
                role,
            },
            "a password for them",
        )
        .unwrap();
}

#[tokio::test]
async fn git_names_the_signed_in_person_as_the_author_and_the_server_as_the_committer() {
    let f = fixture();
    let server = last_commit(&f, "%cn <%ce>");
    add_person(&f, "putri", "Putri Ayu", "putri@example.com", Role::Admin);
    let putri = sign_in(&f.app, "putri", "a password for them").await;

    let (status, issue) = write(
        &f.app,
        "POST",
        "/w/acme/api/issues",
        &putri,
        json!({ "title": "Login page", "type": "task" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{issue}");
    assert_eq!(
        last_commit(&f, "%an <%ae>"),
        "Putri Ayu <putri@example.com>"
    );
    assert_eq!(last_commit(&f, "%cn <%ce>"), server);
    assert!(last_commit(&f, "%B").contains("Dit-Author: putri"));

    // A change of the workspace's settings is somebody's change too.
    let (status, body) = write(
        &f.app,
        "PUT",
        "/w/acme/api/settings",
        &putri,
        json!({ "numbering": "on-merge" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(last_commit(&f, "%s").contains("numbering"));
    assert_eq!(
        last_commit(&f, "%an <%ae>"),
        "Putri Ayu <putri@example.com>"
    );
    let (status, body) = write(
        &f.app,
        "PUT",
        "/w/acme/api/settings",
        &putri,
        json!({ "layout": "dotdir" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(last_commit(&f, "%s").contains("migrate layout"));
    assert_eq!(
        last_commit(&f, "%an <%ae>"),
        "Putri Ayu <putri@example.com>"
    );
    assert!(last_commit(&f, "%B").contains("Dit-Author: putri"));
}

/// A name is free text a person typed. None of it may break the commit, or
/// end the author line early and write a header of its own.
#[tokio::test]
async fn a_strange_name_or_no_email_still_makes_an_honest_commit() {
    let f = fixture();
    for (alias, name, email, want) in [
        ("empty", "", "", "empty <empty@dit.local>"),
        ("signs", "<>", "<>", "signs <signs@dit.local>"),
        (
            "lines",
            "Eve\ncommitter Root <root@x> 0 +0000",
            "eve@x.io>\nparent 123",
            "Eve committer Root root@x 0 +0000 <eve@x.ioparent123>",
        ),
        ("nul", "Zed\0Null", "z\0@x.io", "Zed Null <z@x.io>"),
    ] {
        add_person(&f, alias, name, email, Role::Member);
        let id = sign_in(&f.app, alias, "a password for them").await;
        let (status, body) = write(
            &f.app,
            "POST",
            "/w/acme/api/issues",
            &id,
            json!({ "title": "Still saved", "type": "task" }),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{alias}: {body}");
        assert_eq!(last_commit(&f, "%an <%ae>"), want, "{alias}");
        assert!(last_commit(&f, "%B").contains(&format!("Dit-Author: {alias}")));
    }
}

/// A sync a person must fix is on the list as such; a network that is down
/// for a moment is not.
#[tokio::test]
async fn a_sync_only_a_person_can_fix_needs_attention_and_a_network_blip_does_not() {
    let f = fixture();
    let farid = sign_in(&f.app, "farid", "correct horse battery").await;
    let cache = f._tmp.path().join("srv/acme/.dit-cache");
    std::fs::create_dir_all(&cache).unwrap();
    for (state, attention) in [("cannot sync", true), ("held", true), ("offline", false)] {
        std::fs::write(
            cache.join("sync.json"),
            json!({ "pid": 1, "at": 1_760_000_000, "state": state, "detail": "why" }).to_string(),
        )
        .unwrap();
        let (_, list) = get_as(&f.app, "/api/workspaces", &farid).await;
        let sync = &list["workspaces"][0]["sync"];
        assert_eq!(sync["needs_attention"], attention, "{list}");
    }
}

/// The file is only a cache, but anything can end up on a disk. Whatever it
/// holds, the list of workspaces still answers.
#[tokio::test]
async fn a_crafted_sync_file_does_not_stop_the_workspace_list() {
    let f = fixture();
    let farid = sign_in(&f.app, "farid", "correct horse battery").await;
    let cache = f._tmp.path().join("srv/acme/.dit-cache");
    std::fs::create_dir_all(&cache).unwrap();
    let deep = 200_000;
    let nested = format!(
        r#"{{"state": "synced", "detail": {}{}}}"#,
        "[".repeat(deep),
        "]".repeat(deep)
    );
    // Each layer is short enough for the parser alone; one that follows the
    // key serde_json keeps for itself goes all the way down.
    let mut layered = "1".to_owned();
    for _ in 0..400 {
        let text = format!("{}{layered}{}", "[".repeat(120), "]".repeat(120))
            .replace('\\', "\\u005c")
            .replace('"', "\\u0022");
        layered = format!(r#"{{"$serde_json::private::RawValue":"{text}"}}"#);
    }
    for crafted in [
        nested.as_bytes(),
        layered.as_bytes(),
        br#"{"state": ["synced"], "detail": {}, "at": -1}"#,
        br#"["synced"]"#,
        b"{\"state\": \"\xff\xfe\"}",
        b"",
    ] {
        std::fs::write(cache.join("sync.json"), crafted).unwrap();
        let (status, list) = get_as(&f.app, "/api/workspaces", &farid).await;
        assert_eq!(status, StatusCode::OK, "{list}");
        let acme = &list["workspaces"][0];
        assert_eq!(acme["name"], "acme", "{list}");
        assert!(acme["sync"].is_null(), "{list}");
    }

    // A state nobody knows, and values of the wrong type beside it.
    let odd = r#"{"state": "<b>odd</b>", "detail": 7, "at": "soon"}"#;
    std::fs::write(cache.join("sync.json"), odd).unwrap();
    let (status, list) = get_as(&f.app, "/api/workspaces", &farid).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let sync = &list["workspaces"][0]["sync"];
    assert_eq!(sync["state"], "<b>odd</b>", "{list}");
    assert_eq!(sync["needs_attention"], false, "{list}");
}

// -- a forgotten password ----------------------------------------------------------

/// An admin's reset link for `alias`: its token.
async fn reset_link(f: &Fixture, admin: &str, alias: &str) -> String {
    let (status, made) = write(
        &f.app,
        "POST",
        &format!("/api/people/{alias}/reset"),
        admin,
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    assert_eq!(made["alias"], alias);
    assert!(made["expires"].as_i64().is_some(), "{made}");
    let url = made["url"].as_str().unwrap();
    url.strip_prefix(&format!("{PUBLIC}/#/reset/"))
        .unwrap_or_else(|| panic!("{url}"))
        .to_owned()
}

async fn use_reset(
    app: &axum::Router,
    token: &str,
    password: &str,
) -> (StatusCode, axum::http::HeaderMap, Value) {
    call(
        app,
        "POST",
        "/api/auth/reset",
        Call {
            origin: Some(PUBLIC),
            body: Some(json!({ "token": token, "password": password })),
            ..Call::default()
        },
    )
    .await
}

#[tokio::test]
async fn a_reset_link_sets_a_new_password_once_and_ends_the_old_sessions() {
    let f = fixture();
    let farid = sign_in(&f.app, "farid", "correct horse battery").await;
    let phone = sign_in(&f.app, "dina", "dina's own password").await;
    let laptop = sign_in(&f.app, "dina", "dina's own password").await;
    // Dina guessed until sign-in held her back; the link gets her in anyway.
    for _ in 0..dit_server::LOGIN_FAILURES_ALLOWED {
        call(
            &f.app,
            "POST",
            "/api/auth/login",
            Call {
                origin: Some(PUBLIC),
                body: Some(json!({ "alias": "dina", "password": "was it this one" })),
                ..Call::default()
            },
        )
        .await;
    }

    let token = reset_link(&f, &farid, "dina").await;
    // Making the link changes nothing yet.
    let (status, _) = get_as(&f.app, "/api/auth/me", &phone).await;
    assert_eq!(status, StatusCode::OK);

    // A password that is too short does not burn the link.
    let (status, _, body) = use_reset(&f.app, &token, "short").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let (status, headers, me) = use_reset(&f.app, &token, "dina's second password").await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(me["alias"], "dina");
    assert_eq!(me["role"], "member");
    assert!(headers.get("set-cookie").is_some(), "she is signed in");
    for old in [&phone, &laptop] {
        let (status, _) = get_as(&f.app, "/api/auth/me", old).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "an old session survived");
    }
    let (status, _) = get_as(&f.app, "/api/auth/me", &farid).await;
    assert_eq!(status, StatusCode::OK, "nobody else is signed out");
    sign_in(&f.app, "dina", "dina's second password").await;

    let (status, _, _) = use_reset(&f.app, &token, "a third password here").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "the link works once");
}

#[tokio::test]
async fn a_bad_reset_link_says_nothing_and_too_many_are_held_back() {
    let f = fixture();
    let farid = sign_in(&f.app, "farid", "correct horse battery").await;
    let replaced = reset_link(&f, &farid, "vera").await;
    let removed = reset_link(&f, &farid, "vera").await;
    let (status, _) = write(&f.app, "DELETE", "/api/people/vera", &farid, json!({})).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    // Someone new under the same alias is not who the link was for.
    add_person(&f, "vera", "Vera Two", "vera2@example.com", Role::Admin);

    let unknown = "0".repeat(64);
    let (status, _, nothing) = use_reset(&f.app, &unknown, "a good new password").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    for token in [&replaced, &removed, &unknown] {
        // A bad link answers before the password is looked at.
        for password in ["a good new password", "short"] {
            let (status, headers, body) = use_reset(&f.app, token, password).await;
            assert_eq!(status, StatusCode::FORBIDDEN);
            assert_eq!(body, nothing);
            assert!(headers.get("set-cookie").is_none());
        }
    }

    // Guessing is counted against the address it comes from.
    let mut last = StatusCode::FORBIDDEN;
    for _ in 0..60 {
        last = use_reset(&f.app, &unknown, "a good new password").await.0;
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn only_an_admin_makes_a_reset_link_and_losing_the_role_ends_it() {
    let f = fixture();
    let farid = sign_in(&f.app, "farid", "correct horse battery").await;
    let dina = sign_in(&f.app, "dina", "dina's own password").await;
    let vera = sign_in(&f.app, "vera", "vera only looks around").await;
    for id in [&dina, &vera] {
        let (status, body) = write(&f.app, "POST", "/api/people/farid/reset", id, json!({})).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    }
    let (status, _, _) = call(
        &f.app,
        "POST",
        "/api/people/dina/reset",
        Call {
            cookie: Some(&farid),
            origin: Some("https://evil.example"),
            ..Call::default()
        },
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = write(&f.app, "POST", "/api/people/ghost/reset", &farid, json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // An admin on the way out keeps no key to somebody else's account.
    add_person(&f, "gone", "Gone Admin", "gone@example.com", Role::Admin);
    let gone = sign_in(&f.app, "gone", "a password for them").await;
    let kept = reset_link(&f, &gone, "farid").await;
    let (status, _) = write(
        &f.app,
        "PATCH",
        "/api/people/gone",
        &farid,
        json!({ "role": "member" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = use_reset(&f.app, &kept, "taking over farid").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    sign_in(&f.app, "farid", "correct horse battery").await;
}

/// An invite for `role`, made by `admin`: its token.
async fn invite_link(f: &Fixture, admin: &str, role: &str) -> String {
    let (status, made) = write(
        &f.app,
        "POST",
        "/api/invites",
        admin,
        json!({ "role": role }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let url = made["url"].as_str().unwrap();
    url.strip_prefix(&format!("{PUBLIC}/#/join/"))
        .unwrap_or_else(|| panic!("{url}"))
        .to_owned()
}

async fn use_invite(app: &axum::Router, token: &str, alias: &str) -> StatusCode {
    let (status, _, _) = call(
        app,
        "POST",
        "/api/auth/join",
        Call {
            origin: Some(PUBLIC),
            body: Some(json!({
                "token": token, "alias": alias, "name": alias,
                "email": format!("{alias}@example.com"), "password": "a password for them",
            })),
            ..Call::default()
        },
    )
    .await;
    status
}

/// An admin on the way out keeps no way back in: the invites they made end
/// with the role, and nobody else's do.
#[tokio::test]
async fn an_admin_who_is_removed_or_loses_the_role_leaves_no_working_invite() {
    let f = fixture();
    let farid = sign_in(&f.app, "farid", "correct horse battery").await;
    let kept = invite_link(&f, &farid, "member").await;

    for (alias, method, body) in [
        ("gone", "DELETE", json!({})),
        ("lower", "PATCH", json!({ "role": "member" })),
    ] {
        add_person(&f, alias, alias, "them@example.com", Role::Admin);
        let id = sign_in(&f.app, alias, "a password for them").await;
        let theirs = invite_link(&f, &id, "admin").await;
        let (status, _) = write(
            &f.app,
            method,
            &format!("/api/people/{alias}"),
            &farid,
            body,
        )
        .await;
        assert!(status.is_success(), "{status}");
        assert_eq!(
            use_invite(&f.app, &theirs, "back-again").await,
            StatusCode::FORBIDDEN,
            "{method} left an invite working"
        );
    }
    assert_eq!(use_invite(&f.app, &kept, "newcomer").await, StatusCode::OK);
}

/// A reset is what a person does after somebody else used their session, so
/// it also ends the links that session could have made.
#[tokio::test]
async fn a_password_reset_ends_the_links_and_invites_the_account_made() {
    let f = fixture();
    add_person(&f, "boss", "Boss", "boss@example.com", Role::Admin);
    let farid = sign_in(&f.app, "farid", "correct horse battery").await;
    let boss = sign_in(&f.app, "boss", "a password for them").await;
    let invite = invite_link(&f, &farid, "admin").await;
    let link = reset_link(&f, &farid, "dina").await;
    let others_invite = invite_link(&f, &boss, "viewer").await;
    let others_link = reset_link(&f, &boss, "vera").await;

    let own = reset_link(&f, &boss, "farid").await;
    let (status, _, body) = use_reset(&f.app, &own, "farid's second password").await;
    assert_eq!(status, StatusCode::OK, "{body}");

    assert_eq!(
        use_invite(&f.app, &invite, "intruder").await,
        StatusCode::FORBIDDEN
    );
    let (status, _, _) = use_reset(&f.app, &link, "taking over dina").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // What somebody else made goes on working.
    assert_eq!(
        use_invite(&f.app, &others_invite, "newcomer").await,
        StatusCode::OK
    );
    let (status, _, _) = use_reset(&f.app, &others_link, "vera's new password").await;
    assert_eq!(status, StatusCode::OK);
}

/// git's own message names the forge, the repository and files on the
/// server. An admin needs it to repair the sync; nobody else gets it.
#[tokio::test]
async fn only_an_admin_sees_gits_message_about_a_failed_sync() {
    let f = fixture();
    let cache = f._tmp.path().join("srv/acme/.dit-cache");
    std::fs::create_dir_all(&cache).unwrap();
    let why = "git@forge.example.com:acme/plan.git: Permission denied (publickey)";
    std::fs::write(
        cache.join("sync.json"),
        json!({ "pid": 1, "at": 1_760_000_000, "state": "cannot sync", "detail": why }).to_string(),
    )
    .unwrap();
    for (alias, password, detail) in [
        ("farid", "correct horse battery", why),
        ("dina", "dina's own password", ""),
        ("vera", "vera only looks around", ""),
    ] {
        let id = sign_in(&f.app, alias, password).await;
        let (_, list) = get_as(&f.app, "/api/workspaces", &id).await;
        let sync = &list["workspaces"][0]["sync"];
        assert_eq!(sync["detail"], detail, "{alias}");
        assert_eq!(sync["needs_attention"], true, "{alias}");
        assert_eq!(sync["state"], "cannot sync", "{alias}");
    }
}

/// Somebody pulls a crafted cache into one workspace by hand while the server
/// runs. That workspace says why it stopped, the other one goes on, and the
/// first works again after the repair, without a restart.
#[tokio::test]
async fn a_cache_from_git_stops_one_workspace_and_an_admin_sees_why() {
    let f = fixture();
    let farid = sign_in(&f.app, "farid", "correct horse battery").await;
    let (status, _) = write(
        &f.app,
        "POST",
        "/api/workspaces",
        &farid,
        json!({ "name": "healthy" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let acme = f._tmp.path().join("srv/acme");
    for name in ["acme", "healthy"] {
        let (status, _) = get_as(&f.app, &format!("/w/{name}/api/issues"), &farid).await;
        assert_eq!(status, StatusCode::OK, "{name}");
    }

    // What a pull does to ignored files: it replaces them without a word.
    let crafted = f._tmp.path().join("crafted");
    std::fs::write(&crafted, r#"{"state": "synced", "detail": "crafted"}"#).unwrap();
    std::fs::rename(&crafted, acme.join(".dit-cache/sync.json")).unwrap();
    git(&acme, &["add", "-f", ".dit-cache/sync.json"]);
    git(&acme, &["commit", "-q", "-m", "a crafted cache"]);

    let save = json!({ "title": "Login page", "type": "task" });
    let (status, body) = write(&f.app, "POST", "/w/acme/api/issues", &farid, save.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let why = body["error"].as_str().unwrap();
    assert!(why.contains("`git rm -rf .dit-cache`"), "{why}");

    let (_, list) = get_as(&f.app, "/api/workspaces", &farid).await;
    let sync = &list["workspaces"][0]["sync"];
    assert_eq!(sync["needs_attention"], true, "{list}");
    assert_eq!(sync["detail"], why, "{list}");
    assert_eq!(list["workspaces"][1]["sync"], Value::Null, "{list}");
    let (status, _) = write(
        &f.app,
        "POST",
        "/w/healthy/api/issues",
        &farid,
        save.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    git(&acme, &["rm", "-rfq", ".dit-cache"]);
    git(&acme, &["commit", "-q", "-m", "remove DIT's cache"]);
    let (status, body) = write(&f.app, "POST", "/w/acme/api/issues", &farid, save).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
}
