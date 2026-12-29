//! Morse 2: running scenarios and sending one request — the pin only a green run may move, proofs,
//! bodies read from HEAD.

use dit_core::{Dit, ReindexMode};
use dit_vcs::Repo;

use super::{
    inline, morse_workspace, point_at, serve, spec_with_path_parameter, SCENARIO, SPEC_V1,
};
use crate::{issue_with, workspace, write_doc};

#[test]
fn a_run_reaches_the_server_the_environment_points_at_and_carries_values_along() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, pin) = morse_workspace(tmp.path());
    write_doc(
        &mut dit,
        "docs/api/register.md",
        &SCENARIO.replace("PIN", &pin),
    );
    let port = serve(vec![
        (201, r#"{"data":{"id":"u_7"}}"#),
        (200, r#"{"token":"t0k"}"#),
        (200, r#"{"id":"u_7"}"#),
    ]);
    point_at(tmp.path(), port);

    let outcome = dit.morse_run("register", None).unwrap();
    assert!(outcome.passed(), "{outcome:#?}");
    assert_eq!(outcome.steps.len(), 3);
    assert!(
        outcome.steps[2].url.ends_with("/me"),
        "the path came from the spec, not from the fence: {}",
        outcome.steps[2].url
    );
}

#[test]
fn a_green_run_moves_the_pin_and_the_scenario_reads_fresh_again() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, pin) = morse_workspace(tmp.path());
    write_doc(
        &mut dit,
        "docs/api/register.md",
        &SCENARIO.replace("PIN", &pin),
    );
    // The spec moves, so the scenario goes stale.
    let repo = Repo::open(tmp.path()).unwrap();
    std::fs::write(
        tmp.path().join("api/openapi.yaml"),
        format!("{SPEC_V1}  /health:\n    get:\n      operationId: health\n"),
    )
    .unwrap();
    repo.add(".").unwrap();
    repo.commit("add a health endpoint").unwrap();
    dit.reindex(ReindexMode::All).unwrap();
    assert!(matches!(
        dit.morse_report().unwrap().scenarios[0].health,
        dit_core::ScenarioHealth::Stale { .. }
    ));

    let port = serve(vec![
        (201, r#"{"data":{"id":"u_7"}}"#),
        (200, r#"{"token":"t0k"}"#),
        (200, r#"{"id":"u_7"}"#),
    ]);
    point_at(tmp.path(), port);

    let head = repo.head().unwrap();
    let synced = dit.morse_sync("register", None, "farid").unwrap();
    assert!(synced.run.passed());
    assert_eq!(synced.moved_to.as_deref(), Some(head.as_str()));

    dit.reindex(ReindexMode::All).unwrap();
    let report = dit.morse_report().unwrap();
    assert_eq!(
        report.scenarios[0].health,
        dit_core::ScenarioHealth::Fresh,
        "the pin now says this was proven against the spec as it stands"
    );
    // And only the pin moved: the document a person wrote is otherwise intact.
    let body = dit.read_doc("docs/api/register.md").unwrap();
    assert!(body.contains("# Register"), "{body}");
    assert!(body.contains("requires: [email, password]"), "{body}");
    assert!(body.contains(&format!("commit: {head}")), "{body}");
}

#[test]
fn a_red_run_leaves_the_pin_exactly_where_it_was() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, pin) = morse_workspace(tmp.path());
    write_doc(
        &mut dit,
        "docs/api/register.md",
        &SCENARIO.replace("PIN", &pin),
    );
    let port = serve(vec![(500, r#"{"error":"boom"}"#)]);
    point_at(tmp.path(), port);

    let synced = dit.morse_sync("register", None, "farid").unwrap();
    assert!(!synced.run.passed());
    assert_eq!(
        synced.moved_to, None,
        "a pin that advanced on a red run would be a claim nobody made"
    );
    let body = dit.read_doc("docs/api/register.md").unwrap();
    assert!(body.contains(&format!("commit: {pin}")), "{body}");
}

#[test]
fn a_host_this_machine_never_allowed_stops_the_run_and_names_the_way_out() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, pin) = morse_workspace(tmp.path());
    write_doc(
        &mut dit,
        "docs/api/register.md",
        &SCENARIO.replace("PIN", &pin),
    );
    let port = serve(vec![(200, "{}")]);
    // An environment that points somewhere but allows nothing — what a fresh
    // clone of someone else's scenario looks like.
    std::fs::write(
        tmp.path().join(dit_core::MORSE_LOCAL_PATH),
        format!("envs:\n  local:\n    server: \"http://127.0.0.1:{port}\"\n    vars:\n      email: a\n      password: b\n"),
    )
    .unwrap();

    let outcome = dit.morse_run("register", None).unwrap();
    assert!(!outcome.passed());
    assert!(outcome.steps.is_empty(), "nothing was attempted");
    let refused = outcome.refused.unwrap();
    assert!(refused.contains("dit morse allow 127.0.0.1"), "{refused}");
}

#[test]
fn a_spec_declaring_a_relative_server_says_what_to_do_about_it() {
    // Generated specs very often say `servers: - url: /` — "wherever this is
    // deployed". Real workspaces are full of them, and failing later as a
    // malformed URL sends the reader looking in the wrong place.
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    dit.init_workflow(&[]).unwrap();
    std::fs::create_dir_all(tmp.path().join("api")).unwrap();
    std::fs::write(
        tmp.path().join("api/openapi.yaml"),
        "openapi: 3.0.3\nservers:\n  - url: /\n    description: local\npaths:\n  /me:\n    get:\n      operationId: getCurrentUser\n",
    )
    .unwrap();
    std::fs::create_dir_all(tmp.path().join(".dit")).unwrap();
    std::fs::write(
        tmp.path().join(".dit/config.yaml"),
        "schema_version: 1\nlayout: root\nnumbering: local\nspecs:\n  - { id: auth, path: api/openapi.yaml }\n",
    )
    .unwrap();
    let repo = Repo::open(tmp.path()).unwrap();
    repo.add(".").unwrap();
    repo.commit("a spec with a relative server").unwrap();
    let pin = repo.head().unwrap();

    let mut dit = Dit::open(tmp.path()).unwrap();
    dit.reindex(ReindexMode::All).unwrap();
    write_doc(
        &mut dit,
        "docs/api/s.md",
        &format!("```dit-morse\nscenario: s\nspec: {{ id: auth, commit: {pin} }}\nenv: local\nsteps:\n  - id: me\n    operation: auth/getCurrentUser\n```\n"),
    );

    let err = dit.morse_run("s", None).unwrap_err().to_string();
    assert!(err.contains("relative"), "{err}");
    assert!(err.contains("morse.local.yaml"), "{err}");
    assert!(
        err.contains("server:"),
        "the message has to carry the fix: {err}"
    );
}

#[test]
fn a_step_that_leaves_a_path_parameter_unfilled_is_broken_before_anything_runs() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, _) = morse_workspace(tmp.path());
    let pin = spec_with_path_parameter(tmp.path(), &mut dit);
    write_doc(
        &mut dit,
        "docs/api/user.md",
        &format!(
            "```dit-morse\nscenario: fetch\nspec: {{ id: auth, commit: {pin} }}\nsteps:\n  - id: one\n    operation: auth/getUser\n```\n"
        ),
    );
    let report = dit.morse_report().unwrap();
    match &report.scenarios[0].health {
        dit_core::ScenarioHealth::Broken { reasons } => {
            assert_eq!(reasons.len(), 1, "{reasons:?}");
            assert!(
                reasons[0].contains("`id`") && reasons[0].contains("params:"),
                "names the parameter and the fix: {}",
                reasons[0]
            );
        }
        other => panic!("sending the literal `{{id}}` is a request nobody wrote; got {other:?}"),
    }
}

#[test]
fn a_path_parameter_reaches_the_server_through_the_whole_path() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, _) = morse_workspace(tmp.path());
    let pin = spec_with_path_parameter(tmp.path(), &mut dit);
    write_doc(
        &mut dit,
        "docs/api/user.md",
        &format!(
            "```dit-morse\nscenario: fetch\nspec: {{ id: auth, commit: {pin} }}\nenv: local\nrequires: [email, password]\nsteps:\n  - id: create\n    operation: auth/createUser\n    body: {{ email: \"{{{{email}}}}\" }}\n    capture: {{ user_id: $.data.id }}\n  - id: one\n    operation: auth/getUser\n    params: {{ id: \"{{{{user_id}}}}\" }}\n    expect: {{ status: 200 }}\n```\n"
        ),
    );
    assert_eq!(
        dit.morse_report().unwrap().scenarios[0].health,
        dit_core::ScenarioHealth::Fresh
    );
    let port = serve(vec![(201, r#"{"data":{"id":"u_7"}}"#), (200, "{}")]);
    point_at(tmp.path(), port);
    let outcome = dit.morse_run("fetch", None).unwrap();
    assert!(outcome.passed(), "{outcome:#?}");
    assert!(
        outcome.steps[1].url.ends_with("/users/u_7"),
        "the spec's `{{id}}` was filled from `params:`: {}",
        outcome.steps[1].url
    );
}

#[test]
fn a_step_calling_another_spec_is_resolved_and_sent_against_that_spec() {
    // Register against `auth`, then subscribe against `billing`: each step
    // names its own spec, so each must be looked up in — and sent to the
    // server of — that spec, not the scenario's first one.
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (_, _) = morse_workspace(root);
    let auth_port = serve(vec![(201, r#"{"data":{"id":"u_7"}}"#)]);
    let billing_port = serve(vec![(200, "{}")]);
    std::fs::write(
        root.join("api/openapi.yaml"),
        SPEC_V1.replace(
            "http://localhost:3000",
            &format!("http://127.0.0.1:{auth_port}"),
        ),
    )
    .unwrap();
    std::fs::write(
        root.join("api/billing.yaml"),
        format!(
            "openapi: 3.0.3\ninfo:\n  title: Acme Billing\n  version: \"1.0.0\"\nservers:\n  - url: \"http://127.0.0.1:{billing_port}\"\npaths:\n  /subscriptions:\n    post:\n      operationId: subscribe\n"
        ),
    )
    .unwrap();
    std::fs::write(
        root.join(".dit/config.yaml"),
        "schema_version: 1\nlayout: root\nnumbering: local\nspecs:\n  - { id: auth, path: api/openapi.yaml }\n  - { id: billing, path: api/billing.yaml }\n",
    )
    .unwrap();
    let repo = Repo::open(root).unwrap();
    repo.add(".").unwrap();
    repo.commit("register the billing spec").unwrap();
    let pin = repo.head().unwrap();
    let mut dit = Dit::open(root).unwrap();
    dit.reindex(ReindexMode::All).unwrap();
    std::fs::write(
        root.join(dit_core::MORSE_LOCAL_PATH),
        "allow_hosts:\n  - 127.0.0.1\n",
    )
    .unwrap();
    write_doc(
        &mut dit,
        "docs/api/subscribe.md",
        &format!(
            "```dit-morse\nscenario: subscribe\nspec: {{ id: auth, commit: {pin} }}\nsteps:\n  - id: create\n    operation: auth/createUser\n    expect: {{ status: 201 }}\n  - id: pay\n    operation: billing/subscribe\n    expect: {{ status: 200 }}\n```\n"
        ),
    );

    let outcome = dit.morse_run("subscribe", None).unwrap();
    assert!(outcome.passed(), "{outcome:#?}");
    assert!(
        outcome.steps[0]
            .url
            .starts_with(&format!("http://127.0.0.1:{auth_port}/")),
        "{}",
        outcome.steps[0].url
    );
    assert_eq!(
        outcome.steps[1].url,
        format!("http://127.0.0.1:{billing_port}/subscriptions"),
        "the billing step went to billing's server"
    );
}

/// ADR 0024: a green sync records where it was proven. The environment is
/// part of the claim — the scenario above is proven on `local`, and nothing
/// is said about any other environment until someone runs it there.
#[test]
fn a_green_sync_records_the_environment_it_was_proven_in() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, pin) = morse_workspace(tmp.path());
    write_doc(
        &mut dit,
        "docs/api/register.md",
        &SCENARIO.replace("PIN", &pin),
    );
    let port = serve(vec![
        (201, r#"{"data":{"id":"u_7"}}"#),
        (200, r#"{"token":"t0k"}"#),
        (200, r#"{"id":"u_7"}"#),
    ]);
    point_at(tmp.path(), port);

    let synced = dit.morse_sync("register", None, "farid").unwrap();
    assert!(synced.run.passed());
    assert_eq!(synced.env, "local", "the fence's env: names where it ran");

    let body = dit.read_doc("docs/api/register.md").unwrap();
    let fence = dit_parse::morse_fences(&body).remove(0);
    let parsed = dit_parse::parse_morse_scenario(&fence.body).unwrap();
    assert_eq!(parsed.proven.len(), 1, "{body}");
    assert_eq!(parsed.proven[0].env, "local");
    assert_eq!(parsed.proven[0].commit, synced.moved_to.clone().unwrap());
    assert_eq!(parsed.proven[0].on.len(), "2026-09-27".len());
    assert!(body.contains("# Register"), "the prose is intact: {body}");
}

#[test]
fn a_red_sync_records_no_proof() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, pin) = morse_workspace(tmp.path());
    write_doc(
        &mut dit,
        "docs/api/register.md",
        &SCENARIO.replace("PIN", &pin),
    );
    let port = serve(vec![(500, r#"{"error":"boom"}"#)]);
    point_at(tmp.path(), port);

    let synced = dit.morse_sync("register", None, "farid").unwrap();
    assert!(!synced.run.passed());
    let body = dit.read_doc("docs/api/register.md").unwrap();
    assert!(!body.contains("proven:"), "{body}");
}

/// ADR 0024: a proof is judged like the pin. Fresh while the spec stands
/// where it was proven, stale the moment the spec moves — and the other
/// environment, never proven, is simply absent rather than assumed.
#[test]
fn a_proof_reads_fresh_until_the_spec_moves() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, pin) = morse_workspace(tmp.path());
    write_doc(
        &mut dit,
        "docs/api/register.md",
        &SCENARIO.replace("PIN", &pin),
    );
    let port = serve(vec![
        (201, r#"{"data":{"id":"u_7"}}"#),
        (200, r#"{"token":"t0k"}"#),
        (200, r#"{"id":"u_7"}"#),
    ]);
    point_at(tmp.path(), port);
    assert!(dit
        .morse_sync("register", None, "farid")
        .unwrap()
        .run
        .passed());
    dit.reindex(ReindexMode::All).unwrap();

    let proofs = dit.morse_report().unwrap().scenarios[0].proofs.clone();
    assert_eq!(proofs.len(), 1, "{proofs:?}");
    assert_eq!(proofs[0].env, "local");
    assert!(proofs[0].holds(), "{proofs:?}");

    let repo = Repo::open(tmp.path()).unwrap();
    std::fs::write(
        tmp.path().join("api/openapi.yaml"),
        format!("{SPEC_V1}  /health:\n    get:\n      operationId: health\n"),
    )
    .unwrap();
    repo.add(".").unwrap();
    repo.commit("add a health endpoint").unwrap();
    dit.reindex(ReindexMode::All).unwrap();

    let proofs = dit.morse_report().unwrap().scenarios[0].proofs.clone();
    assert_eq!(
        proofs[0].health,
        dit_core::ProofHealth::Stale { commits: 1 }
    );
    assert!(!proofs[0].holds());
}

/// ADR 0024, end to end: with `proof: required`, an issue whose blockers are
/// done is still held back until the scenario it needs holds for its env.
/// This is the week the table in the ADR describes — "done upstream" kept
/// turning a downstream issue ready against a seam that did not answer.
#[test]
fn proof_required_holds_an_issue_until_its_scenario_is_proven_in_its_env() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, pin) = morse_workspace(tmp.path());
    write_doc(
        &mut dit,
        "docs/api/register.md",
        &SCENARIO.replace("PIN", &pin),
    );
    let mut wf = dit_model::Workflow::default_workflow();
    wf.coordination.readiness.proof = dit_model::ProofMode::Required;
    let repo = Repo::open(tmp.path()).unwrap();
    std::fs::create_dir_all(tmp.path().join(".dit/schema")).unwrap();
    std::fs::write(
        tmp.path().join(".dit/schema/workflow.yaml"),
        dit_parse::write_workflow(&wf),
    )
    .unwrap();
    repo.add(".").unwrap();
    repo.commit("ask for proof").unwrap();
    dit.reindex(ReindexMode::All).unwrap();

    let screen = issue_with(
        &mut dit,
        "Sign-up screen",
        dit_core::FieldPatch {
            needs_scenarios: Some(vec!["register".into()]),
            env: Some("local".into()),
            ..Default::default()
        },
    );
    let ready = dit.ready(None, None).unwrap();
    assert!(ready.iter().all(|r| r.issue.issue.id != screen), "unproven");
    let held = dit.unproven(None, None).unwrap();
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0].issue.issue.id, screen);
    assert_eq!(
        held[0].readiness,
        dit_model::Readiness::Unproven {
            scenarios: vec!["register".into()]
        }
    );

    let port = serve(vec![
        (201, r#"{"data":{"id":"u_7"}}"#),
        (200, r#"{"token":"t0k"}"#),
        (200, r#"{"id":"u_7"}"#),
    ]);
    point_at(tmp.path(), port);
    assert!(dit
        .morse_sync("register", None, "farid")
        .unwrap()
        .run
        .passed());
    dit.reindex(ReindexMode::All).unwrap();

    let ready = dit.ready(None, None).unwrap();
    assert!(
        ready.iter().any(|r| r.issue.issue.id == screen),
        "proven now"
    );
    assert!(dit.unproven(None, None).unwrap().is_empty());
}
fn send_draft(op: &str, params: &[(&str, &str)]) -> dit_core::SendDraft {
    dit_core::SendDraft {
        target: dit_core::SendTarget::Operation(dit_model::OperationRef::parse(op).unwrap()),
        params: params
            .iter()
            .map(|(k, v)| ((*k).to_owned(), dit_model::MorseValue::Str((*v).to_owned())))
            .collect(),
        query: vec![],
        headers: vec![],
        body: None,
        expect: dit_model::Expect {
            status: Some(200),
            json: vec![],
        },
        capture: vec![],
    }
}

#[test]
fn one_operation_is_sent_through_the_same_gates_as_a_run() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, _) = morse_workspace(tmp.path());
    spec_with_path_parameter(tmp.path(), &mut dit);
    let port = serve(vec![(200, r#"{"id":"u_7"}"#)]);
    point_at(tmp.path(), port);

    let sent = dit
        .morse_send(&send_draft("auth/getUser", &[("id", "u_7")]), Some("local"))
        .unwrap();
    assert!(sent.passed(), "{sent:#?}");
    assert!(
        sent.steps[0].url.ends_with("/users/u_7"),
        "{}",
        sent.steps[0].url
    );

    let runs = dit.morse_runs().unwrap();
    assert_eq!(
        runs[0].key, "send:auth/getUser",
        "a send is kept like a run, in the index only"
    );
    assert!(runs[0].run.passed);

    // An operation the spec does not describe has no method or path to send.
    let err = dit
        .morse_send(&send_draft("auth/nowhere", &[]), Some("local"))
        .unwrap_err();
    assert!(err.to_string().contains("auth/nowhere"), "{err}");
}

#[test]
fn a_send_to_a_host_this_machine_does_not_allow_sends_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, _) = morse_workspace(tmp.path());
    std::fs::write(
        tmp.path().join(dit_core::MORSE_LOCAL_PATH),
        "envs:\n  local:\n    server: \"http://127.0.0.1:9\"\nallow_hosts: []\n",
    )
    .unwrap();
    let sent = dit
        .morse_send(&send_draft("auth/getCurrentUser", &[]), Some("local"))
        .unwrap();
    assert!(sent
        .refused
        .as_deref()
        .unwrap()
        .contains("dit morse allow 127.0.0.1"));
    assert!(sent.steps.is_empty(), "nothing was sent");
}

/// Like `serve`, and hands back each request's raw body.
fn serve_recording(
    responses: Vec<(u16, &'static str)>,
) -> (u16, std::sync::mpsc::Receiver<Vec<u8>>) {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for (index, stream) in listener.incoming().enumerate() {
            let Ok(mut stream) = stream else { break };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let mut len = 0usize;
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                let header = header.trim_end();
                if header.is_empty() {
                    break;
                }
                if let Some(v) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0u8; len];
            reader.read_exact(&mut body).unwrap();
            let (status, text) = responses.get(index).copied().unwrap_or((500, "{}"));
            let _ = stream.write_all(
                format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len()).as_bytes(),
            );
            let _ = tx.send(body);
            if index + 1 >= responses.len() {
                break;
            }
        }
    });
    (port, rx)
}

fn upload_scenario(pin: &str, file: &str) -> String {
    format!(
        "```dit-morse\nscenario: upload\nspec: {{ id: auth, commit: {pin} }}\nenv: local\nsteps:\n  - id: send\n    operation: auth/createUser\n    raw: {{ type: application/octet-stream, file: {file} }}\n```\n"
    )
}

#[test]
fn a_file_a_body_sends_is_read_from_head_not_the_working_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, pin) = morse_workspace(tmp.path());
    std::fs::create_dir_all(tmp.path().join("fixtures")).unwrap();
    std::fs::write(
        tmp.path().join("fixtures/payload.bin"),
        b"committed\x00bytes",
    )
    .unwrap();
    let repo = Repo::open(tmp.path()).unwrap();
    repo.add("fixtures").unwrap();
    repo.commit("a fixture").unwrap();
    write_doc(
        &mut dit,
        "docs/api/upload.md",
        &upload_scenario(&pin, "fixtures/payload.bin"),
    );
    // An edit nobody committed is not what a scenario sends.
    std::fs::write(tmp.path().join("fixtures/payload.bin"), b"uncommitted edit").unwrap();
    let (port, seen) = serve_recording(vec![(201, "{}")]);
    point_at(tmp.path(), port);
    let outcome = dit.morse_run("upload", None).unwrap();
    assert!(outcome.steps[0].error.is_none(), "{outcome:#?}");
    assert_eq!(seen.recv().unwrap(), b"committed\x00bytes");
}

#[test]
fn an_ignored_or_uncommitted_file_is_never_sent() {
    // The case ADR 0027 exists for: a fence in a pull request naming a
    // git-ignored file full of secrets. It is not in HEAD, so nothing goes.
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, pin) = morse_workspace(tmp.path());
    std::fs::write(tmp.path().join(".gitignore"), ".dit-cache/\nsecrets.env\n").unwrap();
    std::fs::write(tmp.path().join("secrets.env"), "API_KEY=hunter2").unwrap();
    let repo = Repo::open(tmp.path()).unwrap();
    repo.add(".gitignore").unwrap();
    repo.commit("ignore secrets").unwrap();
    write_doc(
        &mut dit,
        "docs/api/upload.md",
        &upload_scenario(&pin, "secrets.env"),
    );
    let (port, seen) = serve_recording(vec![(201, "{}")]);
    point_at(tmp.path(), port);
    let err = dit.morse_run("upload", None).unwrap_err();
    assert!(
        err.to_string().contains("secrets.env") && err.to_string().contains("HEAD"),
        "{err}"
    );
    assert!(
        seen.recv_timeout(std::time::Duration::from_millis(300))
            .is_err(),
        "nothing reached the server"
    );
}

fn send_draft_for(target: dit_core::SendTarget) -> dit_core::SendDraft {
    dit_core::SendDraft {
        target,
        params: vec![],
        query: vec![],
        headers: vec![],
        body: None,
        expect: dit_core::Expect::default(),
        capture: vec![],
    }
}

#[test]
fn a_request_no_spec_describes_is_sent_to_the_spec_s_host() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, _) = morse_workspace(tmp.path());
    let port = serve(vec![(204, "{}")]);
    point_at(tmp.path(), port);
    let outcome = dit
        .morse_send(
            &send_draft_for(dit_core::SendTarget::Request {
                spec: "auth".into(),
                request: inline("ping", "post", "/internal/ping"),
            }),
            Some("local"),
        )
        .unwrap();
    assert!(outcome.steps[0].error.is_none(), "{outcome:#?}");
    assert_eq!(outcome.steps[0].method, "POST");
    assert_eq!(
        outcome.steps[0].url,
        format!("http://127.0.0.1:{port}/internal/ping")
    );
}

#[test]
fn a_new_request_cannot_name_a_host_or_an_unknown_verb() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, _) = morse_workspace(tmp.path());
    for (method, path) in [
        ("GET", "https://evil.test/x"),
        ("GET", "//evil.test/x"),
        ("FETCH", "/x"),
    ] {
        let err = dit
            .morse_send(
                &send_draft_for(dit_core::SendTarget::Request {
                    spec: "auth".into(),
                    request: inline("x", method, path),
                }),
                Some("local"),
            )
            .unwrap_err();
        assert!(
            matches!(err, dit_core::DitError::Refuse(_)),
            "{method} {path}: {err}"
        );
    }
}
