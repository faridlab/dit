//! The workbench (ADR 0023, ADR 0027): editing steps, scenarios and requests in their fence.

use dit_core::Dit;
use dit_vcs::Repo;

use super::{inline, morse_workspace, SCENARIO};
use crate::{issue_with, write_doc};

const WITH_PROSE: &str = "# Register\n\nWhy this chain exists, in a person's words.\n\n";

fn step_me_checking(value: &str) -> dit_model::MorseStep {
    dit_parse::parse_morse_scenario(&format!(
        "scenario: x\nspec: {{ id: auth, commit: y }}\nsteps:\n  - id: me\n    operation: auth/getCurrentUser\n    headers: {{ Authorization: \"Bearer {{{{token}}}}\" }}\n    expect:\n      status: 200\n      jsonpath:\n        $.name: \"{value}\"\n"
    ))
    .unwrap()
    .steps
    .remove(0)
}

#[test]
fn a_step_saved_from_the_screen_lands_in_its_fence_and_nothing_else_moves() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, pin) = morse_workspace(tmp.path());
    let doc = format!(
        "{WITH_PROSE}{}\nAfterword.\n",
        SCENARIO
            .replace("PIN", &pin)
            .trim_start_matches("# Register\n\n")
    );
    write_doc(&mut dit, "docs/api/register.md", &doc);

    let detail = dit.morse_scenario("register").unwrap();
    assert!(detail.editable);
    assert_eq!(detail.scenario.steps.len(), 3);

    dit.morse_save_step("register", step_me_checking("Ada"), None, "farid")
        .unwrap();

    let body = dit.read_doc("docs/api/register.md").unwrap();
    assert!(
        body.starts_with(WITH_PROSE),
        "the prose above is untouched: {body}"
    );
    assert!(body.ends_with("```\n\nAfterword.\n"), "and below: {body}");
    let saved = dit.morse_scenario("register").unwrap().scenario;
    assert_eq!(
        saved.steps.len(),
        3,
        "an existing step is replaced, not added"
    );
    assert_eq!(saved.steps[2], step_me_checking("Ada"));
    assert_eq!(
        dit.morse_report().unwrap().scenarios[0].health,
        dit_core::ScenarioHealth::Fresh,
        "the index was brought up to date by the same write"
    );
}

#[test]
fn a_new_step_that_reads_a_new_name_adds_it_to_requires() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, pin) = morse_workspace(tmp.path());
    write_doc(
        &mut dit,
        "docs/api/register.md",
        &SCENARIO.replace("PIN", &pin),
    );
    let mut extra = step_me_checking("Ada");
    extra.id = "again".into();
    extra.headers = vec![(
        "X-Api-Key".into(),
        dit_model::MorseValue::Str("{{api_key}}".into()),
    )];
    dit.morse_save_step("register", extra, None, "farid")
        .unwrap();
    let saved = dit.morse_scenario("register").unwrap().scenario;
    assert_eq!(saved.steps.last().unwrap().id, "again");
    assert_eq!(
        saved.requires,
        vec![
            "email".to_owned(),
            "password".to_owned(),
            "api_key".to_owned()
        ],
        "a new name is recorded as a name the environment must provide — never a value"
    );
}

#[test]
fn a_fence_with_a_comment_is_not_rewritten_from_the_screen() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, pin) = morse_workspace(tmp.path());
    write_doc(
        &mut dit,
        "docs/api/register.md",
        &SCENARIO
            .replace("PIN", &pin)
            .replace("env: local\n", "env: local   # the dev box\n"),
    );
    assert!(!dit.morse_scenario("register").unwrap().editable);
    let err = dit
        .morse_save_step("register", step_me_checking("Ada"), None, "farid")
        .unwrap_err();
    assert!(err.to_string().contains("comment"), "{err}");
    assert!(
        dit.read_doc("docs/api/register.md")
            .unwrap()
            .contains("# the dev box"),
        "the person's words survive"
    );
}

#[test]
fn a_scenario_created_from_the_screen_is_pinned_where_the_spec_stands() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, _) = morse_workspace(tmp.path());
    write_doc(&mut dit, "docs/api/auth.md", "# Auth\n\nNotes.\n");
    // In this workspace the spec lives in the same repo, so HEAD is wherever
    // the last commit left it — and HEAD is what "pinned now" means.
    let pin = Repo::open(tmp.path()).unwrap().head().unwrap();
    let created = dit
        .morse_create_scenario(
            "docs/api/auth.md",
            "whoami",
            "auth",
            Some("local"),
            step_me_checking("Ada"),
            vec![],
            "farid",
        )
        .unwrap();
    assert_eq!(created.spec.commit, pin, "pinned at the spec's HEAD");
    assert_eq!(created.requires, vec!["token".to_owned()]);
    let body = dit.read_doc("docs/api/auth.md").unwrap();
    assert!(
        body.starts_with("# Auth\n\nNotes.\n\n```dit-morse\n"),
        "{body}"
    );
    let report = dit.morse_report().unwrap();
    assert_eq!(report.scenarios[0].scenario, "whoami");
    assert_eq!(report.scenarios[0].health, dit_core::ScenarioHealth::Fresh);

    let err = dit
        .morse_create_scenario(
            "docs/api/other.md",
            "whoami",
            "auth",
            None,
            step_me_checking("Ada"),
            vec![],
            "farid",
        )
        .unwrap_err();
    assert!(
        err.to_string().contains("already"),
        "names are unique: {err}"
    );
}

#[test]
fn a_credential_written_out_is_refused_before_it_can_reach_a_commit() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, pin) = morse_workspace(tmp.path());
    write_doc(
        &mut dit,
        "docs/api/register.md",
        &SCENARIO.replace("PIN", &pin),
    );
    let mut leaky = step_me_checking("Ada");
    leaky.headers = vec![(
        "Authorization".into(),
        dit_model::MorseValue::Str("Bearer eyJhbGciOiJIUzI1NiJ9.abc.def".into()),
    )];
    let err = dit
        .morse_save_step("register", leaky.clone(), None, "farid")
        .unwrap_err();
    assert!(
        err.to_string().contains("Authorization") && err.to_string().contains("{{"),
        "names the field and the fix: {err}"
    );
    let err = dit
        .morse_create_scenario(
            "docs/api/x.md",
            "leak",
            "auth",
            None,
            leaky,
            vec![],
            "farid",
        )
        .unwrap_err();
    assert!(err.to_string().contains("Authorization"), "{err}");
    assert!(
        !dit.read_doc("docs/api/register.md")
            .unwrap()
            .contains("eyJ"),
        "git history does not forget, so nothing was written"
    );
}

fn three_step_scenario(dit: &mut Dit, pin: &str) {
    write_doc(
        dit,
        "docs/api/register.md",
        &format!(
            "# Register\n\nWhy this chain exists.\n\n```dit-morse\nscenario: register\nspec: {{ id: auth, commit: {pin} }}\nenv: local\nsteps:\n  - id: create\n    operation: auth/createUser\n  - id: login\n    operation: auth/loginUser\n  - id: me\n    operation: auth/getCurrentUser\n```\n\nAfter the chain.\n"
        ),
    );
}

fn step_ids(dit: &Dit, scenario: &str) -> Vec<String> {
    dit.morse_scenario(scenario)
        .unwrap()
        .scenario
        .steps
        .iter()
        .map(|s| s.id.clone())
        .collect()
}

#[test]
fn steps_are_moved_duplicated_renamed_and_deleted_one_commit_each() {
    use dit_core::ScenarioEdit as E;
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, pin) = morse_workspace(tmp.path());
    three_step_scenario(&mut dit, &pin);
    let repo = Repo::open(tmp.path()).unwrap();
    let commits = |repo: &Repo| {
        repo.git(&["rev-list", "--count", "HEAD"])
            .unwrap()
            .trim()
            .parse::<u32>()
            .unwrap()
    };
    let before = commits(&repo);

    dit.morse_edit_scenario(
        "register",
        E::MoveStep {
            step: "me".into(),
            to: 0,
        },
        "farid",
    )
    .unwrap();
    assert_eq!(step_ids(&dit, "register"), ["me", "create", "login"]);
    dit.morse_edit_scenario(
        "register",
        E::DuplicateStep {
            step: "login".into(),
            as_id: "login-again".into(),
        },
        "farid",
    )
    .unwrap();
    assert_eq!(
        step_ids(&dit, "register"),
        ["me", "create", "login", "login-again"]
    );
    dit.morse_edit_scenario(
        "register",
        E::RenameStep {
            step: "me".into(),
            to: "whoami".into(),
        },
        "farid",
    )
    .unwrap();
    dit.morse_edit_scenario(
        "register",
        E::DeleteStep {
            step: "login-again".into(),
        },
        "farid",
    )
    .unwrap();
    assert_eq!(step_ids(&dit, "register"), ["whoami", "create", "login"]);
    assert_eq!(commits(&repo), before + 4, "one commit per edit");

    let doc = dit.read_doc("docs/api/register.md").unwrap();
    assert!(
        doc.starts_with("# Register\n\nWhy this chain exists.\n\n```dit-morse\n"),
        "{doc}"
    );
    assert!(
        doc.ends_with("```\n\nAfter the chain.\n"),
        "the prose is untouched: {doc}"
    );

    // Ids stay unique, and a step that is not there is named as such.
    for (edit, what) in [
        (
            E::RenameStep {
                step: "create".into(),
                to: "login".into(),
            },
            "taken",
        ),
        (
            E::DuplicateStep {
                step: "create".into(),
                as_id: "whoami".into(),
            },
            "taken",
        ),
        (
            E::RenameStep {
                step: "create".into(),
                to: "two words".into(),
            },
            "one word",
        ),
        (
            E::DeleteStep {
                step: "nope".into(),
            },
            "no step",
        ),
    ] {
        let err = dit
            .morse_edit_scenario("register", edit, "farid")
            .unwrap_err();
        assert!(
            matches!(
                err,
                dit_core::DitError::Refuse(_) | dit_core::DitError::Missing(_)
            ),
            "{what}: {err}"
        );
    }
}

#[test]
fn a_scenario_s_environment_and_required_names_are_edited_in_its_fence() {
    use dit_core::ScenarioEdit as E;
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, pin) = morse_workspace(tmp.path());
    three_step_scenario(&mut dit, &pin);
    dit.morse_edit_scenario("register", E::SetEnv(Some("staging".into())), "farid")
        .unwrap();
    dit.morse_edit_scenario(
        "register",
        E::SetRequires(vec!["email".into(), "password".into()]),
        "farid",
    )
    .unwrap();
    let s = dit.morse_scenario("register").unwrap().scenario;
    assert_eq!(s.env.as_deref(), Some("staging"));
    assert_eq!(s.requires, ["email", "password"]);
    dit.morse_edit_scenario("register", E::SetEnv(None), "farid")
        .unwrap();
    assert_eq!(dit.morse_scenario("register").unwrap().scenario.env, None);
}

#[test]
fn a_scenario_is_renamed_or_deleted_unless_an_issue_names_it() {
    use dit_core::ScenarioEdit as E;
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, pin) = morse_workspace(tmp.path());
    three_step_scenario(&mut dit, &pin);

    dit.morse_edit_scenario(
        "register",
        E::Rename {
            to: "sign-up".into(),
        },
        "farid",
    )
    .unwrap();
    assert!(matches!(
        dit.morse_scenario("register"),
        Err(dit_core::DitError::Missing(_))
    ));
    assert_eq!(step_ids(&dit, "sign-up").len(), 3);

    // An issue that needs the scenario would lose its gate silently.
    let needing = issue_with(
        &mut dit,
        "Ship sign-up",
        dit_core::FieldPatch {
            needs_scenarios: Some(vec!["sign-up".into()]),
            ..Default::default()
        },
    );
    let err = dit
        .morse_edit_scenario("sign-up", E::Rename { to: "join".into() }, "farid")
        .unwrap_err();
    assert!(
        err.to_string().contains("Ship sign-up"),
        "names the issue: {err}"
    );
    let err = dit.morse_delete_scenario("sign-up", "farid").unwrap_err();
    assert!(err.to_string().contains("Ship sign-up"), "{err}");

    let mut tx = dit.transaction("farid").unwrap();
    tx.set_fields(
        &needing,
        dit_core::FieldPatch {
            needs_scenarios: Some(vec![]),
            ..Default::default()
        },
    )
    .unwrap();
    tx.commit("let go of it").unwrap();
    dit.morse_delete_scenario("sign-up", "farid").unwrap();
    assert!(matches!(
        dit.morse_scenario("sign-up"),
        Err(dit_core::DitError::Missing(_))
    ));
    let doc = dit.read_doc("docs/api/register.md").unwrap();
    assert_eq!(
        doc,
        "# Register\n\nWhy this chain exists.\n\nAfter the chain.\n"
    );

    // A name already in use is refused.
    three_step_scenario(&mut dit, &pin);
    write_doc(
        &mut dit,
        "docs/api/other.md",
        &format!("```dit-morse\nscenario: other\nspec: {{ id: auth, commit: {pin} }}\nsteps:\n  - id: a\n    operation: auth/createUser\n```\n"),
    );
    let err = dit
        .morse_edit_scenario(
            "other",
            E::Rename {
                to: "register".into(),
            },
            "farid",
        )
        .unwrap_err();
    assert!(err.to_string().contains("register"), "{err}");
}

#[test]
fn a_new_request_is_saved_into_a_scenario_with_its_step_in_one_commit() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, pin) = morse_workspace(tmp.path());
    three_step_scenario(&mut dit, &pin);
    let step = dit_model::MorseStep {
        id: "ping".into(),
        operation: dit_model::StepTarget::Inline("ping".into()),
        params: vec![],
        headers: vec![],
        query: vec![],
        body: None,
        expect: dit_core::Expect {
            status: Some(204),
            json: vec![],
        },
        capture: vec![],
    };
    dit.morse_save_step(
        "register",
        step.clone(),
        Some(inline("ping", "post", "/internal/ping")),
        "farid",
    )
    .unwrap();
    let s = dit.morse_scenario("register").unwrap().scenario;
    assert_eq!(
        s.requests,
        [inline("ping", "POST", "/internal/ping")],
        "stored as people write it"
    );
    assert_eq!(
        s.steps.last().unwrap().operation,
        dit_model::StepTarget::Inline("ping".into())
    );
    // Editing the request changes it in place.
    dit.morse_save_step(
        "register",
        step,
        Some(inline("ping", "GET", "/internal/health")),
        "farid",
    )
    .unwrap();
    let s = dit.morse_scenario("register").unwrap().scenario;
    assert_eq!(s.requests, [inline("ping", "GET", "/internal/health")]);

    // A new scenario can start from one, too.
    let created = dit
        .morse_create_scenario(
            "docs/api/ping.md",
            "ping-only",
            "auth",
            None,
            dit_model::MorseStep {
                id: "p".into(),
                ..s.steps.last().unwrap().clone()
            },
            vec![inline("ping", "GET", "/internal/health")],
            "farid",
        )
        .unwrap();
    assert_eq!(created.requests.len(), 1);
}

#[test]
fn a_request_another_step_calls_is_not_redefined_from_under_it() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut dit, pin) = morse_workspace(tmp.path());
    three_step_scenario(&mut dit, &pin);
    let calling = |id: &str| dit_model::MorseStep {
        id: id.into(),
        operation: dit_model::StepTarget::Inline("ping".into()),
        params: vec![],
        headers: vec![],
        query: vec![],
        body: None,
        expect: dit_core::Expect::default(),
        capture: vec![],
    };
    dit.morse_save_step(
        "register",
        calling("first"),
        Some(inline("ping", "GET", "/ping")),
        "farid",
    )
    .unwrap();
    // A second step reusing the request as it stands is fine…
    dit.morse_save_step(
        "register",
        calling("second"),
        Some(inline("ping", "GET", "/ping")),
        "farid",
    )
    .unwrap();
    // …but changing it from one step would silently change the other.
    let err = dit
        .morse_save_step(
            "register",
            calling("second"),
            Some(inline("ping", "POST", "/other")),
            "farid",
        )
        .unwrap_err();
    assert!(
        err.to_string().contains("first"),
        "names the other step: {err}"
    );
}
