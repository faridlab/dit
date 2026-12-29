//! Coordination (ADR 0015): claims, readiness, lanes, the inbox and `workflow init`.

use dit_core::{ClaimOptions, Dit, LaneSpec};
use dit_model::FieldPatch;

use crate::{draft, issue_with, workspace};

#[test]
fn claim_guards_readiness_exclusivity_and_renewal() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let blocker = issue_with(&mut dit, "Backend endpoint", Default::default());
    let waiter = issue_with(
        &mut dit,
        "Frontend integration",
        dit_core::FieldPatch {
            blocked_by: Some(vec![blocker]),
            ..Default::default()
        },
    );

    // Blocked: the waiter cannot claim while the blocker is not through the gate.
    let err = dit
        .claim(&waiter, "fe-1", ClaimOptions::default())
        .unwrap_err();
    assert!(
        err.to_string().contains("blockers not through the gate"),
        "{err}"
    );
    assert!(
        err.to_string().contains(blocker.short_ref().as_str()),
        "{err}"
    );

    // Through the gate: claim lands as one commit and is readable back.
    issue_with(
        &mut dit,
        "Backend endpoint",
        dit_core::FieldPatch {
            status: Some("done".into()),
            ..Default::default()
        },
    );
    // The patch above targeted the same issue? No: it created a new one.
    // Mark the actual blocker done.
    let mut tx = dit.transaction("be-1").unwrap();
    tx.set_fields(
        &blocker,
        dit_core::FieldPatch {
            status: Some("done".into()),
            ..Default::default()
        },
    )
    .unwrap();
    tx.commit("blocker done").unwrap();

    dit.claim(&waiter, "fe-1", ClaimOptions::default()).unwrap();
    let got = dit.get(waiter.as_str()).unwrap().unwrap();
    assert_eq!(got.issue.claimed_by.as_deref(), Some("fe-1"));
    assert!(got.issue.claimed_at.is_some());

    // A foreign live claim is refused with the way out named.
    let err = dit
        .claim(&waiter, "be-1", ClaimOptions::default())
        .unwrap_err();
    assert!(err.to_string().contains("--takeover"), "{err}");

    // Own live claim + plain claim again: nothing to write.
    let again = dit.claim(&waiter, "fe-1", ClaimOptions::default()).unwrap();
    assert!(!again.wrote, "{again:?}");

    // Renewal refreshes silently.
    let renew = dit
        .claim(
            &waiter,
            "fe-1",
            ClaimOptions {
                renew: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(renew.wrote);

    // Release clears the pair; then another actor can claim.
    dit.claim(
        &waiter,
        "fe-1",
        ClaimOptions {
            release: true,
            ..Default::default()
        },
    )
    .unwrap();
    let got = dit.get(waiter.as_str()).unwrap().unwrap();
    assert_eq!(got.issue.claimed_by, None);
    dit.claim(&waiter, "be-1", ClaimOptions::default()).unwrap();
}

#[test]
fn a_stale_claim_is_takable_and_renew_on_foreign_stale_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let id = issue_with(&mut dit, "Abandoned claim", Default::default());
    // Hand-age the claim far past any TTL.
    let mut tx = dit.transaction("fe-1").unwrap();
    tx.set_fields(
        &id,
        dit_core::FieldPatch {
            claimed_by: Some("fe-1".into()),
            claimed_at: Some("2020-01-01T00:00:00Z".into()),
            ..Default::default()
        },
    )
    .unwrap();
    tx.commit("old claim").unwrap();

    // Plain claim by another actor takes the stale claim over.
    dit.claim(&id, "be-1", ClaimOptions::default()).unwrap();
    let got = dit.get(id.as_str()).unwrap().unwrap();
    assert_eq!(got.issue.claimed_by.as_deref(), Some("be-1"));

    // Re-age and try --renew from the foreign actor: refused, naming the move.
    let mut tx = dit.transaction("be-1").unwrap();
    tx.set_fields(
        &id,
        dit_core::FieldPatch {
            claimed_at: Some("2020-01-01T00:00:00Z".into()),
            ..Default::default()
        },
    )
    .unwrap();
    tx.commit("re-age").unwrap();
    let err = dit
        .claim(
            &id,
            "fe-1",
            ClaimOptions {
                renew: true,
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(err.to_string().contains("stale"), "{err}");
}

#[test]
fn ready_admits_only_what_the_gate_admits() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let blocker = issue_with(
        &mut dit,
        "Backend in review",
        dit_core::FieldPatch {
            status: Some("review".into()),
            ..Default::default()
        },
    );
    let waiter = issue_with(
        &mut dit,
        "Frontend waiting",
        dit_core::FieldPatch {
            blocked_by: Some(vec![blocker]),
            lane: Some("frontend".into()),
            ..Default::default()
        },
    );

    // Default gate (terminal): the review blocker keeps the waiter out.
    let ready = dit.ready(None, None).unwrap();
    assert!(ready.iter().all(|r| r.issue.issue.id != waiter));

    // --until review admits it for this call only.
    let ready = dit.ready(None, Some("review")).unwrap();
    assert!(ready.iter().any(|r| r.issue.issue.id == waiter));

    // Lane filter narrows to the lane's issues.
    let ready = dit.ready(Some("backend"), Some("review")).unwrap();
    assert!(ready.is_empty(), "the blocker is not in the backend lane");

    // An unknown status in --until is a refusal, not an empty answer.
    assert!(dit.ready(None, Some("shipping")).is_err());
}

#[test]
fn workflow_init_scaffolds_and_is_idempotent() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let lanes = vec![
        LaneSpec {
            id: "backend".into(),
            label: "Backend".into(),
            owners: vec!["be-1".into()],
        },
        LaneSpec {
            id: "frontend".into(),
            label: "Frontend".into(),
            owners: vec!["fe-1".into()],
        },
    ];
    let first = dit.init_workflow(&lanes).unwrap();
    assert!(first.lanes_written && first.coordination_written);

    let yaml = std::fs::read_to_string(".dit/schema/workflow.yaml")
        .or_else(|_| std::fs::read_to_string(tmp.path().join(".dit/schema/workflow.yaml")))
        .unwrap();
    assert!(yaml.contains("lanes:"), "{yaml}");
    assert!(yaml.contains("id: backend"), "{yaml}");
    assert!(yaml.contains("coordination:"), "{yaml}");

    // Second run: nothing written, hand edits to the schema survive.
    let hand_edited = format!("{yaml}\n# a hand comment stays\n");
    std::fs::write(tmp.path().join(".dit/schema/workflow.yaml"), &hand_edited).unwrap();
    let second = dit.init_workflow(&lanes).unwrap();
    assert_eq!(
        second,
        dit_core::WorkflowInitReport::default(),
        "idempotent: nothing to do"
    );
    let after = std::fs::read_to_string(tmp.path().join(".dit/schema/workflow.yaml")).unwrap();
    assert!(after.contains("# a hand comment stays"), "{after}");

    // The registry is only an ordering hint now (ADR 0019); lane_counts
    // reads the data. Put one issue in each lane and the hint orders them.
    for (title, lane) in [
        ("Serves the flow", "backend"),
        ("Draws the flow", "frontend"),
    ] {
        let mut tx = dit.transaction("farid").unwrap();
        let id = tx.create_issue(draft(title)).unwrap();
        tx.set_fields(
            &id,
            FieldPatch {
                lane: Some(lane.into()),
                ..Default::default()
            },
        )
        .unwrap();
        tx.commit("lane a member").unwrap();
    }
    let counts = dit.lane_counts().unwrap();
    let names: Vec<&str> = counts.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, vec!["backend", "frontend"], "registry order holds");
}

#[test]
fn workflow_init_seeds_the_evidence_report_template_and_hand_edits_survive() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let lanes = vec![LaneSpec {
        id: "backend".into(),
        label: "Backend".into(),
        owners: vec!["be-1".into()],
    }];
    let first = dit.init_workflow(&lanes).unwrap();
    assert!(first.report_template_written);
    let path = tmp.path().join(".dit/templates/integration-report.md");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("## Expectation"), "{text}");
    assert!(text.contains("## Request"), "{text}");

    // A hand edit survives the second run; the report stays unwritten.
    std::fs::write(
        &path,
        format!(
            "{text}<!-- tuned -->
"
        ),
    )
    .unwrap();
    let second = dit.init_workflow(&lanes).unwrap();
    assert!(!second.report_template_written);
    assert!(std::fs::read_to_string(&path).unwrap().contains("tuned"));
}

#[test]
fn the_inbox_lists_threads_the_lane_has_not_answered() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    dit.init_workflow(&[
        LaneSpec {
            id: "backend".into(),
            label: "Backend".into(),
            owners: vec!["be-1".into()],
        },
        LaneSpec {
            id: "frontend".into(),
            label: "Frontend".into(),
            owners: vec![],
        },
    ])
    .unwrap();

    let api = issue_with(
        &mut dit,
        "Endpoint returns 500",
        dit_core::FieldPatch {
            lane: Some("backend".into()),
            ..Default::default()
        },
    );
    let ui = issue_with(
        &mut dit,
        "Page renders the panel",
        dit_core::FieldPatch {
            lane: Some("frontend".into()),
            ..Default::default()
        },
    );

    // A frontend question on the backend issue: unanswered for backend.
    let mut tx = dit.transaction("fe-1").unwrap();
    let root = tx
        .comment(&api, "fe-1", None, "expected JSON, got HTML — see report")
        .unwrap();
    tx.commit("question").unwrap();

    let inbox = dit.inbox(Some("backend")).unwrap();
    assert_eq!(inbox.len(), 1, "{inbox:?}");
    assert_eq!(inbox[0].issue.issue.id, api);
    assert_eq!(inbox[0].root.body, "expected JSON, got HTML — see report");
    assert_eq!(inbox[0].last_author, "fe-1");
    assert_eq!(inbox[0].replies, 0);

    // The lane filter: the same thread is not the frontend's inbox (the
    // issue is not theirs), and an own-thread never waits on its own lane.
    assert!(dit.inbox(Some("frontend")).unwrap().is_empty());

    // The owner answers: the thread leaves the inbox.
    let mut tx = dit.transaction("be-1").unwrap();
    tx.comment(
        &api,
        "be-1",
        Some(&root),
        "fixed in the cast hint; probe green",
    )
    .unwrap();
    tx.commit("answer").unwrap();
    assert!(dit.inbox(Some("backend")).unwrap().is_empty());

    // A follow-up question reopens it, and the count of replies reflects the
    // thread's depth.
    let mut tx = dit.transaction("fe-1").unwrap();
    tx.comment(
        &api,
        "fe-1",
        Some(&root),
        "confirmed on the second route — one more?",
    )
    .unwrap();
    tx.commit("follow-up").unwrap();
    let inbox = dit.inbox(Some("backend")).unwrap();
    assert_eq!(inbox.len(), 1);
    assert_eq!(
        inbox[0].replies, 2,
        "root + two replies, replies counted past the root"
    );
    assert_eq!(inbox[0].last_author, "fe-1");

    // The owners-empty lane falls back to the issue's assignees as its
    // voice: a stranger's thread waits, an assignee's own note does not.
    let mut tx = dit.transaction("be-1").unwrap();
    tx.set_fields(
        &ui,
        dit_core::FieldPatch {
            assignees: Some(vec!["fe-1".to_owned()]),
            ..Default::default()
        },
    )
    .unwrap();
    tx.commit("assign").unwrap();
    let mut tx = dit.transaction("be-1").unwrap();
    tx.comment(
        &ui,
        "be-1",
        None,
        "the panel flashes on load — backend eyes?",
    )
    .unwrap();
    tx.commit("question on ui").unwrap();
    assert_eq!(dit.inbox(Some("frontend")).unwrap().len(), 1);
}

/// A deleted blocker has no status. Lending it `cancelled` counted the missing
/// issue as finished in a workflow where that is an ordinary end status.
#[test]
fn a_missing_blocker_is_broken_in_every_workflow() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let gone = issue_with(&mut dit, "Deleted", FieldPatch::default());
    let waiting = issue_with(
        &mut dit,
        "Waits",
        FieldPatch {
            blocked_by: Some(vec![gone]),
            ..Default::default()
        },
    );
    let mut tx = dit.transaction("farid").unwrap();
    tx.delete_issue(&gone).unwrap();
    tx.commit("delete").unwrap();
    drop(dit);
    let schema = tmp.path().join(".dit/schema");
    std::fs::create_dir_all(&schema).unwrap();
    std::fs::write(
        schema.join("workflow.yaml"),
        "statuses:\n  - { id: todo, label: To do, category: todo }\n  \
         - { id: cancelled, label: Closed, category: done, terminal: true }\n",
    )
    .unwrap();

    let mut dit = Dit::open(tmp.path()).unwrap();
    assert!(dit.ready(None, None).unwrap().is_empty());
    let refused = dit.claim(&waiting, "farid", ClaimOptions::default());
    assert!(
        refused
            .as_ref()
            .is_err_and(|e| e.to_string().contains("broken dependencies")),
        "{refused:?}"
    );
}

/// Reopen the workspace with the default workflow asking for proof (ADR 0024).
fn proof_required(dit: Dit, path: &std::path::Path) -> Dit {
    drop(dit);
    let mut workflow = dit_model::Workflow::default_workflow();
    workflow.coordination.readiness.proof = dit_model::ProofMode::Required;
    with_workflow(path, &dit_parse::write_workflow(&workflow))
}

fn with_workflow(path: &std::path::Path, text: &str) -> Dit {
    let schema = path.join(".dit/schema");
    std::fs::create_dir_all(&schema).unwrap();
    std::fs::write(schema.join("workflow.yaml"), text).unwrap();
    Dit::open(path).unwrap()
}

/// An issue behind a blocker in review, needing a scenario nobody proved.
fn held_behind_a_review(dit: &mut Dit) -> dit_core::IssueId {
    let blocker = issue_with(
        dit,
        "Backend in review",
        FieldPatch {
            status: Some("review".into()),
            ..Default::default()
        },
    );
    issue_with(
        dit,
        "Frontend waiting",
        FieldPatch {
            blocked_by: Some(vec![blocker]),
            needs_scenarios: Some(vec!["register".into()]),
            env: Some("staging".into()),
            ..Default::default()
        },
    )
}

/// Judged at two different gates, an issue held for proof was in neither
/// list: not ready, and not named as held either.
#[test]
fn held_issues_are_judged_at_the_requested_gate() {
    let tmp = tempfile::tempdir().unwrap();
    let dit = workspace(tmp.path());
    let mut dit = proof_required(dit, tmp.path());
    let waiter = held_behind_a_review(&mut dit);

    assert!(dit.ready(None, Some("review")).unwrap().is_empty());
    let held = dit.unproven(None, Some("review")).unwrap();
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0].issue.issue.id, waiter);
    assert!(dit.unproven(None, None).unwrap().is_empty());
}
