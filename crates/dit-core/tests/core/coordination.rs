//! Coordination (ADR 0015): claims, readiness, lanes, the inbox and `workflow init`.

use dit_core::{ClaimOptions, Dit, DitError, IndexState, IssueId, LaneSpec, ReadyRequest};
use dit_model::FieldPatch;
use serde_json::Value;

use crate::{
    commit_outside_dit, draft, file_holding, issue_with, numbered_id, stop_a_rebase, workspace,
    write_issues, BROKEN,
};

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
fn held_behind_a_review(dit: &mut Dit) -> IssueId {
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

/// What `actor` is told at `now`, as a program reads it.
fn ready_json(dit: &Dit, actor: &str, until: Option<&str>, now: &str) -> Value {
    let request = ReadyRequest {
        now: dit_model::parse_rfc3339(now).unwrap(),
        ..ready_request(actor, until)
    };
    dit.ready_list(&request).unwrap().to_json()
}

fn ready_request(actor: &str, until: Option<&str>) -> ReadyRequest {
    ReadyRequest {
        until: until.map(str::to_owned),
        ..ReadyRequest::new(actor)
    }
}

fn ids(list: &Value) -> Vec<&str> {
    list["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["locator"]["id"].as_str().unwrap())
        .collect()
}

const NOON: &str = "2026-06-01T12:00:00Z";

fn claimed_by(actor: &str, at: &str) -> FieldPatch {
    FieldPatch {
        claimed_by: Some(actor.into()),
        claimed_at: Some(at.into()),
        ..Default::default()
    }
}

#[test]
fn the_ready_list_orders_by_priority_then_number_then_id() {
    let tmp = tempfile::tempdir().unwrap();
    drop(workspace(tmp.path()));
    write_issues(tmp.path(), 6, |n| match n {
        1 => "priority: p2\n".to_owned(),
        2 => "priority: p0\n".to_owned(),
        4 | 5 => "priority: p1\n".to_owned(),
        _ => String::new(),
    });
    // Two clones gave both the same number.
    let fifth = "issues/2026/01/issue-5/README.md";
    let text = std::fs::read_to_string(tmp.path().join(fifth)).unwrap();
    let text = text.replace("number: 5", "number: 4");
    commit_outside_dit(tmp.path(), fifth, Some(&text));
    let dit = Dit::open(tmp.path()).unwrap();
    let list = ready_json(&dit, "fe-1", None, NOON);
    let expected: Vec<IssueId> = [2, 4, 5, 1, 3, 6].map(numbered_id).to_vec();
    let expected: Vec<&str> = expected.iter().map(IssueId::as_str).collect();
    assert_eq!(ids(&list["ready"]), expected);
}

#[test]
fn the_ready_list_names_what_it_was_judged_by() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let lane = |lane: &str| FieldPatch {
        lane: Some(lane.into()),
        ..Default::default()
    };
    let id = issue_with(&mut dit, "Mine", lane("backend"));
    issue_with(&mut dit, &"é".repeat(241), lane("frontend"));

    let all = ready_json(&dit, "be-1", None, NOON);
    assert_eq!(all["schema"], "dit.ready");
    assert_eq!(all["version"], 1);
    assert_eq!(all["index"]["state"], "current");
    assert_eq!(all["index"]["revision"], all["index"]["head"]);
    assert_eq!(all["actor"], "be-1");
    assert_eq!(all["lane"], Value::Null);
    assert_eq!(all["pick_from"], "todo");
    assert_eq!(all["proof"], "off");
    assert_eq!(all["claim_ttl_minutes"], 15);
    assert_eq!(all["unreadable_issues"], 0);
    for (list, total) in [("ready", 2), ("held", 0)] {
        assert_eq!(all[list]["availability"], "complete", "{list}");
        assert_eq!(all[list]["total"], total);
        assert_eq!(all[list]["shown"], total);
        assert_eq!(all[list]["more"], serde_json::json!([]));
    }
    assert_eq!(
        all["gate"],
        serde_json::json!({ "effective": "terminal", "configured": "terminal", "overridden": false })
    );
    let long = &all["ready"]["items"][1];
    assert_eq!(long["title"], "é".repeat(240));
    assert_eq!(long["title_truncated"], true);

    let request = ReadyRequest {
        lane: Some("backend".into()),
        workspace: Some("my shop".into()),
        ..ready_request("be 1", None)
    };
    let mine = dit.ready_list(&request).unwrap().to_json();
    assert_eq!(ids(&mine["ready"]), [id.as_str()]);
    assert_eq!(mine["workspace"]["name"], "my shop");
    // The command claims for the actor this was judged for, whatever alias
    // the shell running it has.
    assert_eq!(
        mine["ready"]["items"][0]["claim_command"]["shell"],
        format!("dit -W 'my shop' '--me=be 1' claim {}", id.as_str())
    );

    let unknown = dit.ready_list(&ready_request("be-1", Some("shipping")));
    assert!(matches!(unknown, Err(DitError::Refuse(_))), "{unknown:?}");
}

#[test]
fn a_live_claim_by_another_actor_is_not_pickable() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let id = issue_with(&mut dit, "Held", claimed_by("be-1", NOON));

    let soon = "2026-06-01T12:05:00Z";
    let other = &ready_json(&dit, "fe-1", None, soon)["ready"]["items"][0];
    assert_eq!(other["claim"]["state"], "live");
    assert_eq!(other["claim"]["by"], "be-1");
    assert_eq!(other["claim"]["expires_at"], "2026-06-01T12:15:00Z");
    assert_eq!(other["pickable"], false);
    assert_eq!(other["not_pickable_reason"], "claimed_by_other");
    assert_eq!(other["claim_command"], Value::Null);

    // The holder's own claim stands in nobody's way but the others'.
    let own = &ready_json(&dit, "be-1", None, soon)["ready"]["items"][0];
    assert_eq!(own["claim"]["state"], "live");
    assert_eq!(own["pickable"], true);
    assert_eq!(own["not_pickable_reason"], Value::Null);

    // Expired: anybody's again.
    let expired = &ready_json(&dit, "fe-1", None, "2026-06-01T12:20:00Z")["ready"]["items"][0];
    assert_eq!(expired["claim"]["state"], "stale");
    assert_eq!(expired["pickable"], true);
    assert_eq!(expired["claim_command"]["argv"][3], id.as_str());
}

/// `dit claim` uses the configured gate, whatever gate a listing asked for.
#[test]
fn an_issue_ready_only_under_until_is_not_pickable() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let waiter = held_behind_a_review(&mut dit);

    let list = ready_json(&dit, "fe-1", Some("review"), NOON);
    assert_eq!(
        list["gate"],
        serde_json::json!({ "effective": "review", "configured": "terminal", "overridden": true })
    );
    let item = &list["ready"]["items"][0];
    assert_eq!(item["locator"]["id"], waiter.as_str());
    assert_eq!(item["readiness"], "ready");
    assert_eq!(item["pickable"], false);
    assert_eq!(item["not_pickable_reason"], "blocked_at_configured_gate");
    assert_eq!(item["claim_command"], Value::Null);
}

#[test]
fn a_proof_held_issue_is_listed_under_the_override() {
    let tmp = tempfile::tempdir().unwrap();
    let dit = workspace(tmp.path());
    let mut dit = proof_required(dit, tmp.path());
    let waiter = held_behind_a_review(&mut dit);

    let list = ready_json(&dit, "fe-1", Some("review"), NOON);
    assert_eq!(list["proof"], "required");
    assert!(ids(&list["ready"]).is_empty());
    assert_eq!(ids(&list["held"]), [waiter.as_str()]);
    let item = &list["held"]["items"][0];
    assert_eq!(item["readiness"], "unproven");
    assert_eq!(item["env"], "staging");
    assert_eq!(item["unproven_scenarios"], serde_json::json!(["register"]));
    assert_eq!(item["unproven_omitted"], 0);
    assert_eq!(item["pickable"], false);
    assert_eq!(item["not_pickable_reason"], "unproven");
    assert_eq!(item["claim_command"], Value::Null);
    let configured = ready_json(&dit, "fe-1", None, NOON);
    assert!(ids(&configured["held"]).is_empty());
}

/// Every row's `pickable` against what a claim does a moment later: the list
/// may not promise an issue the claim refuses, nor hide one it grants.
#[test]
fn every_row_agrees_with_what_a_claim_does() {
    for until in [None, Some("review")] {
        let tmp = tempfile::tempdir().unwrap();
        drop(workspace(tmp.path()));
        let mut workflow = dit_model::Workflow::default_workflow();
        workflow.coordination.readiness.proof = dit_model::ProofMode::Required;
        // Picked from, and finished: the claim refuses it at any gate.
        workflow.statuses.insert(
            0,
            dit_model::WorkflowStatus {
                id: "parked".into(),
                label: "Parked".into(),
                terminal: true,
                ..workflow.status("todo").unwrap().clone()
            },
        );
        let mut dit = with_workflow(tmp.path(), &dit_parse::write_workflow(&workflow));
        let now = dit_model::format_rfc3339(time::OffsetDateTime::now_utc());
        let review = issue_with(
            &mut dit,
            "In review",
            FieldPatch {
                status: Some("review".into()),
                ..Default::default()
            },
        );
        let behind = |blocker: IssueId| FieldPatch {
            blocked_by: Some(vec![blocker]),
            ..Default::default()
        };
        issue_with(&mut dit, "Free", FieldPatch::default());
        issue_with(&mut dit, "Own", claimed_by("fe-1", &now));
        issue_with(&mut dit, "Theirs", claimed_by("be-1", &now));
        issue_with(&mut dit, "Expired", claimed_by("be-1", NOON));
        issue_with(
            &mut dit,
            "No time on it",
            FieldPatch {
                claimed_at: None,
                ..claimed_by("be-1", NOON)
            },
        );
        issue_with(&mut dit, "Behind a review", behind(review));
        issue_with(
            &mut dit,
            "Behind a review, theirs",
            FieldPatch {
                blocked_by: Some(vec![review]),
                ..claimed_by("be-1", &now)
            },
        );
        issue_with(
            &mut dit,
            "Finished",
            FieldPatch {
                status: Some("parked".into()),
                ..Default::default()
            },
        );
        issue_with(
            &mut dit,
            "Not proven",
            FieldPatch {
                needs_scenarios: Some(vec!["register".into()]),
                ..Default::default()
            },
        );

        let list = dit.ready_list(&ready_request("fe-1", until)).unwrap();
        let mut seen = Vec::new();
        for item in &list.ready.items {
            let claimed = dit.claim(&item.id, "fe-1", ClaimOptions::default());
            assert_eq!(item.pickable(), claimed.is_ok(), "{item:?}: {claimed:?}");
            let why = item.not_pickable.map_or("pickable", |why| why.as_str());
            if let Err(refused) = claimed {
                let says = match why {
                    "terminal_status" => "is a terminal status",
                    "blocked_at_configured_gate" => "blockers not through the gate",
                    _ => "claimed live by `be-1`",
                };
                assert!(refused.to_string().contains(says), "{why}: {refused}");
            }
            seen.push((item.title.as_str(), why));
        }
        seen.sort();
        let mut expected = vec![
            ("Expired", "pickable"),
            ("Finished", "terminal_status"),
            ("Free", "pickable"),
            ("No time on it", "pickable"),
            ("Own", "pickable"),
            ("Theirs", "claimed_by_other"),
        ];
        if until.is_some() {
            expected.push(("Behind a review", "blocked_at_configured_gate"));
            expected.push(("Behind a review, theirs", "blocked_at_configured_gate"));
        }
        expected.sort();
        assert_eq!(seen, expected, "--until {until:?}");

        // The one difference, on purpose: a claim does not check proof, so
        // the list advises against what the claim would grant.
        assert_eq!(list.held.items.len(), 1);
        assert!(!list.held.items[0].pickable());
        dit.claim(&list.held.items[0].id, "fe-1", ClaimOptions::default())
            .unwrap();
    }
}

/// An issue nobody can read may be the one to start: the list says it is not
/// whole, in every lane, because the lane is in the file.
#[test]
fn an_unreadable_issue_makes_the_ready_list_partial() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let fine = issue_with(&mut dit, "Fine", FieldPatch::default());
    let broken = issue_with(&mut dit, "The broken one", FieldPatch::default());
    let mut tx = dit.transaction("farid").unwrap();
    tx.comment(&broken, "farid", None, "A comment on it")
        .unwrap();
    tx.commit("comment").unwrap();
    for text in ["title: The broken one", "A comment on it"] {
        let file = file_holding(tmp.path(), text);
        commit_outside_dit(tmp.path(), &file, Some(BROKEN));
    }
    dit.catch_up().unwrap();

    for lane in [None, Some("backend".to_owned())] {
        let request = ReadyRequest {
            lane: lane.clone(),
            workspace: Some("acme".into()),
            ..ready_request("fe-1", None)
        };
        let list = dit.ready_list(&request).unwrap().to_json();
        assert_eq!(list["unreadable_issues"], 1, "a comment is not an issue");
        for section in [&list["ready"], &list["held"]] {
            assert_eq!(section["availability"], "partial");
            assert_eq!(section["total"], section["shown"], "none cut");
            assert_eq!(section["omitted"]["limit"], 0);
            assert_eq!(section["more"][0]["shell"], "dit -W acme reindex");
        }
        let expected = if lane.is_none() {
            vec![fine.as_str()]
        } else {
            vec![]
        };
        assert_eq!(ids(&list["ready"]), expected);
    }
}

#[test]
fn a_settled_ready_list_matches_head_or_fails() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    issue_with(&mut dit, "Any", FieldPatch::default());
    let request = ready_request("fe-1", None);
    commit_outside_dit(tmp.path(), "notes.txt", Some("someone else's work\n"));
    let stale = dit.ready_list(&request).unwrap();
    assert_eq!(stale.index.state, IndexState::Behind);
    let settled = dit.ready_list_current(&request).unwrap();
    assert_eq!(settled.index.state, IndexState::Current);

    stop_a_rebase(tmp.path());
    let refused = dit.ready_list_current(&request);
    assert!(
        matches!(refused, Err(DitError::NotCurrent { .. })),
        "{refused:?}"
    );
}

/// Each list is cut on its own, after sorting, and says what it left out and
/// how to read it. A cut list is not one with unreadable issues in it.
#[test]
fn the_ready_list_is_cut_at_its_limit_and_says_so() {
    let tmp = tempfile::tempdir().unwrap();
    drop(proof_required(workspace(tmp.path()), tmp.path()));
    // The last issue is the most urgent; the first 60 wait for a proof.
    write_issues(tmp.path(), 600, |n| match n {
        1..=60 => "needs_scenarios: [register]\n".to_owned(),
        600 => "priority: p0\n".to_owned(),
        _ => "lane: back end\n".to_owned(),
    });
    let dit = Dit::open(tmp.path()).unwrap();
    let read = |lane: Option<&str>, until: Option<&str>, limit: usize| {
        let request = ReadyRequest {
            lane: lane.map(str::to_owned),
            workspace: Some("acme".into()),
            limit,
            ..ready_request("fe-1", until)
        };
        dit.ready_list(&request).unwrap().to_json()
    };
    let shells = |section: &Value| -> Vec<String> {
        let more = section["more"].as_array().unwrap();
        more.iter()
            .map(|m| m["shell"].as_str().unwrap().to_owned())
            .collect()
    };
    let ask = "dit -W acme --me=fe-1 ready";

    let list = read(None, Some("review"), dit_core::DEFAULT_READY_LIMIT);
    let (ready, held) = (&list["ready"], &list["held"]);
    assert_eq!(ids(ready).len(), 50);
    assert_eq!(
        ids(ready)[..2],
        [600, 61].map(|n| numbered_id(n).to_string())
    );
    assert_eq!(ready["availability"], "partial");
    assert_eq!(ready["total"], 540);
    assert_eq!(ready["shown"], 50);
    assert_eq!(ready["omitted"]["limit"], 490);
    assert_eq!(list["unreadable_issues"], 0);
    // Even the highest limit leaves some out, so narrowing is offered too.
    let raise = format!("{ask} --until=review --limit=500 --format=json");
    assert_eq!(shells(ready), [&raise, "dit -W acme workflow lanes"]);
    assert_eq!(held["total"], 60);
    assert_eq!(held["omitted"]["limit"], 10);
    let raise = format!("{ask} --until=review --limit=60 --format=json");
    assert_eq!(shells(held), [raise]);

    // Nothing narrower is left to offer but the whole list as text.
    let lane = &read(Some("back end"), None, 500)["ready"];
    assert_eq!(lane["omitted"]["limit"], 39);
    assert_eq!(shells(lane), [format!("{ask} '--lane=back end'")]);
    assert_eq!(read(None, None, 60)["held"]["availability"], "complete");

    for limit in [0, 501] {
        let request = ReadyRequest {
            limit,
            ..ready_request("fe-1", None)
        };
        let refused = dit.ready_list(&request);
        assert!(matches!(refused, Err(DitError::Refuse(_))), "{refused:?}");
    }
}

#[test]
fn an_issue_past_five_hundred_is_in_the_ready_list() {
    let tmp = tempfile::tempdir().unwrap();
    drop(workspace(tmp.path()));
    write_issues(tmp.path(), 501, |n| match n {
        501 => "priority: p0\n".to_owned(),
        _ => String::new(),
    });
    let dit = Dit::open(tmp.path()).unwrap();
    let list = ready_json(&dit, "fe-1", None, NOON);
    assert_eq!(list["ready"]["total"], 501);
    assert_eq!(ids(&list["ready"])[0], numbered_id(501).as_str());
}
