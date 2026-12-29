//! The index's own tests: every table round-trips what the read path needs.

use dit_model::{
    Comment, DayCount, DependencyKind, EventSource, FieldEvent, Issue, IssueId, IssueKind,
    LinkSource, Priority, Release, ReleaseStatus,
};
use dit_query::{Compiled, Query};
use time::OffsetDateTime;

use super::*;
use crate::issues::ISSUE_SELECT;
use crate::schema::SCHEMA;

fn sample_issue(id: &str, status: &str) -> Issue {
    Issue {
        id: IssueId::parse(id).unwrap(),
        number: None,
        title: "Login timeout".into(),
        kind: IssueKind::Bug,
        status: status.into(),
        priority: Some(Priority::P1),
        reporter: Some("farid".into()),
        assignees: vec!["farid".into(), "budi".into()],
        labels: vec!["auth".into()],
        epic: None,
        estimate: Some(3),
        sprint: None,
        created: "2026-08-16T09:12:00Z".into(),
        updated: "2026-08-16T11:40:00Z".into(),
        due: None,
        start: None,
        blocked_by: vec![],
        fed_by: vec![],
        lane: None,
        flows: Vec::new(),
        claimed_by: None,
        claimed_at: None,
        ai_context: None,
        body: "Users on 3G get logged out.".into(),
        needs_scenarios: Vec::new(),
        proves: Vec::new(),
        env: None,
    }
}

fn dql(text: &str) -> Query {
    dit_query::parse(text).unwrap()
}

#[test]
fn every_selected_issue_column_exists_in_the_schema() {
    // ISSUE_SELECT is the one shared column list; this pins it against the
    // CREATE TABLE so adding a column without updating the list (or vice
    // versa) fails here instead of as a runtime SQL error.
    let table = SCHEMA
        .split("CREATE TABLE IF NOT EXISTS issues (")
        .nth(1)
        .and_then(|rest| rest.split(");").next())
        .expect("the issues CREATE TABLE is present");
    for col in ISSUE_SELECT.split(", ") {
        assert!(
            table.contains(&format!(" {col} ")),
            "ISSUE_SELECT names `{col}` but the issues table does not define it"
        );
    }
}

// ADR 0024: readiness reads these from the index, never from the file,
// so they must survive the round trip — a field read from the file and
// dropped by the index would make `proof: required` see nothing needed.
#[test]
fn seam_fields_round_trip_through_the_index() {
    let mut idx = Index::in_memory().unwrap();
    let mut issue = sample_issue(ID, "todo");
    issue.needs_scenarios = vec!["payslip-pdf".into()];
    issue.proves = vec!["announcements-list".into(), "auth-refresh".into()];
    issue.env = Some("local-hrperf".into());
    idx.upsert_issue(&issue, "p", "s").unwrap();

    let got = idx.get_issue(&issue.id).unwrap().unwrap();
    assert_eq!(got.issue.needs_scenarios, vec!["payslip-pdf"]);
    assert_eq!(got.issue.proves, vec!["announcements-list", "auth-refresh"]);
    assert_eq!(got.issue.env.as_deref(), Some("local-hrperf"));
    let listed = idx
        .search(&dql("status = todo"), None, OffsetDateTime::UNIX_EPOCH)
        .unwrap();
    assert_eq!(listed[0].issue.env.as_deref(), Some("local-hrperf"));
    assert_eq!(listed[0].issue.needs_scenarios, vec!["payslip-pdf"]);

    idx.remove_issue(&issue.id).unwrap();
    assert!(idx.get_issue(&issue.id).unwrap().is_none());
}

#[test]
fn lane_and_claims_round_trip_through_the_index() {
    let mut idx = Index::in_memory().unwrap();
    let mut issue = sample_issue(ID, "todo");
    issue.lane = Some("frontend".into());
    issue.claimed_by = Some("fe-1".into());
    issue.claimed_at = Some("2026-08-16T11:38:00Z".into());
    idx.upsert_issue(&issue, "p", "s").unwrap();

    let got = idx.get_issue(&issue.id).unwrap().unwrap();
    assert_eq!(got.issue.lane.as_deref(), Some("frontend"));
    assert_eq!(got.issue.claimed_by.as_deref(), Some("fe-1"));
    assert_eq!(
        got.issue.claimed_at.as_deref(),
        Some("2026-08-16T11:38:00Z")
    );

    // DQL filters on the lane column end to end.
    let hits = idx
        .search(&dql("lane = frontend"), None, OffsetDateTime::UNIX_EPOCH)
        .unwrap();
    assert_eq!(hits.len(), 1);
    let none = idx
        .search(&dql("lane = backend"), None, OffsetDateTime::UNIX_EPOCH)
        .unwrap();
    assert!(none.is_empty());
}

#[test]
fn comment_threads_round_trip_through_the_index() {
    let mut idx = Index::in_memory().unwrap();
    let issue = sample_issue(ID, "todo");
    idx.upsert_issue(&issue, "p", "s").unwrap();
    let parent_id = IssueId::parse("01K3MA1F7XQW8N2V5RTGBCDEFH").unwrap();
    idx.upsert_comment(
        &issue.id,
        &Comment {
            id: parent_id,
            author: "fe-1".into(),
            created: "2026-08-16T10:00:00Z".into(),
            reply_to: None,
            body: "expected JSON, got HTML".into(),
        },
    )
    .unwrap();
    idx.upsert_comment(
        &issue.id,
        &Comment {
            id: IssueId::parse("01K3MA9ZC2HJ5M8PQRTVWXYZK1").unwrap(),
            author: "be-1".into(),
            created: "2026-08-16T10:20:00Z".into(),
            reply_to: Some(parent_id),
            body: "payload hits the 500 path".into(),
        },
    )
    .unwrap();

    let comments = idx.comments_for(&issue.id).unwrap();
    assert_eq!(comments.len(), 2);
    assert_eq!(comments[0].reply_to, None);
    assert_eq!(comments[1].reply_to, Some(parent_id));

    let feed = idx.recent_comments(10).unwrap();
    assert_eq!(feed.len(), 2);
    assert_eq!(feed[0].comment.reply_to, Some(parent_id), "newest first");
}

fn event(
    field: &str,
    old: Option<&str>,
    new: Option<&str>,
    commit: &str,
    parent: &str,
) -> FieldEvent {
    FieldEvent {
        issue_id: "01K3M9ZXQ2R7VN8P4TDBCEFGHJ".into(),
        field: field.into(),
        old_value: old.map(str::to_owned),
        new_value: new.map(str::to_owned),
        author: "farid".into(),
        commit_sha: commit.into(),
        parent_sha: parent.into(),
        ts: "2026-08-16T10:00:00Z".into(),
        source: EventSource::File,
    }
}

const ID: &str = "01K3M9ZXQ2R7VN8P4TDBCEFGHJ";
const OTHER: &str = "01K3M9ZXQ2ZZZZZZZZZZZZZZZZ";

#[test]
fn what_a_request_form_needs_survives_the_index() {
    let mut index = Index::in_memory().unwrap();
    let spec = StoredMorseSpec {
        spec_id: "party".into(),
        repo: None,
        path: "api/party.yaml".into(),
        head: None,
        title: None,
        version: None,
        problem: None,
        servers: vec![dit_model::SpecServer {
            url: "/".into(),
            description: Some("Development server".into()),
        }],
    };
    let op = dit_model::SpecOperation {
        operation_id: "updateParty".into(),
        method: "PUT".into(),
        path: "/parties/{id}".into(),
        summary: Some("Update Party".into()),
        tag: Some("Parties".into()),
        params: vec![dit_model::SpecParam {
            name: "id".into(),
            location: "path".into(),
            required: true,
        }],
        body: vec![dit_model::SpecField {
            name: "name".into(),
            kind: "string".into(),
            required: true,
        }],
        responses: vec!["200".into(), "404".into()],
    };
    index
        .replace_morse_spec(&spec, std::slice::from_ref(&op))
        .unwrap();
    assert_eq!(index.morse_operations("party").unwrap(), vec![op]);
    assert_eq!(index.morse_specs().unwrap()[0].servers, spec.servers);
}

#[test]
fn a_spec_catalogue_is_replaced_whole_rather_than_merged() {
    let mut index = Index::in_memory().unwrap();
    let spec = |problem: Option<&str>| StoredMorseSpec {
        spec_id: "auth".into(),
        repo: Some("backend".into()),
        path: "services/auth/openapi.yaml".into(),
        head: Some("a3f9c2d".into()),
        title: Some("Acme Auth".into()),
        version: Some("1.4.0".into()),
        problem: problem.map(str::to_owned),
        servers: vec![],
    };
    let op = |id: &str, path: &str| dit_model::SpecOperation {
        operation_id: id.into(),
        method: "POST".into(),
        path: path.into(),
        summary: None,
        ..Default::default()
    };
    index
        .replace_morse_spec(
            &spec(None),
            &[op("createUser", "/users"), op("loginUser", "/s")],
        )
        .unwrap();
    assert_eq!(index.morse_operations("auth").unwrap().len(), 2);

    // The document dropped an operation. The catalogue must drop it too:
    // it is derived, so a leftover row would be the index asserting
    // something the source of truth no longer says.
    index
        .replace_morse_spec(&spec(None), &[op("createUser", "/users")])
        .unwrap();
    let ops = index.morse_operations("auth").unwrap();
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0].operation_id, "createUser");

    let stored = index.morse_specs().unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].title.as_deref(), Some("Acme Auth"));
    assert_eq!(stored[0].repo.as_deref(), Some("backend"));

    index.clear_morse_specs().unwrap();
    assert!(index.morse_specs().unwrap().is_empty());
    assert!(index.morse_operations("auth").unwrap().is_empty());
}

#[test]
fn the_first_document_to_name_a_scenario_keeps_it() {
    let mut index = Index::in_memory().unwrap();
    let at = |path: &str, line: usize, problem: Option<&str>| StoredMorseScenario {
        scenario: "register".into(),
        path: path.into(),
        line,
        spec_id: "auth".into(),
        pin: "a3f9c2d".into(),
        env: Some("local".into()),
        body: "scenario: register".into(),
        problem: problem.map(str::to_owned),
        stale_by: Some(0),
        broken: None,
    };
    assert!(index
        .upsert_morse_scenario(&at("docs/a.md", 3, None))
        .unwrap());
    assert!(
        !index
            .upsert_morse_scenario(&at("docs/b.md", 1, None))
            .unwrap(),
        "a second document naming the same scenario is a warning, not a merge"
    );
    let stored = index.morse_scenarios().unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].path, "docs/a.md");

    // The owning document may move its own fence.
    assert!(index
        .upsert_morse_scenario(&at("docs/a.md", 9, None))
        .unwrap());
    assert_eq!(index.morse_scenarios().unwrap()[0].line, 9);

    // A fence that did not parse is still recorded, so the screen can
    // say which document and line to fix rather than showing nothing.
    assert!(index
        .upsert_morse_scenario(&at("docs/a.md", 9, Some("line 4: bad")))
        .unwrap());
    assert_eq!(
        index.morse_scenarios().unwrap()[0].problem.as_deref(),
        Some("line 4: bad")
    );

    index.clear_morse_scenarios_at("docs/a.md").unwrap();
    assert!(index.morse_scenarios().unwrap().is_empty());
}

// ADR 0025: one file's facts replace its previous rows; resolution is a
// separate pass over every stored import, so an import written before its
// target existed resolves once the target lands, without a re-parse.
#[test]
fn code_facts_are_kept_per_file_and_imports_resolve_in_a_second_pass() {
    use dit_model::{CodeCall, CodeImport, CodeSymbol, FileFacts, SymbolKind};
    let mut index = Index::in_memory().unwrap();
    let facts = FileFacts {
        symbols: vec![CodeSymbol {
            name: "Page".into(),
            kind: SymbolKind::Function,
            line: 3,
            exported: true,
        }],
        imports: vec![CodeImport {
            specifier: "./hooks".into(),
            names: vec!["useThing".into(), "Other".into()],
            reexport: false,
            line: 1,
        }],
        calls: vec![CodeCall {
            callee: "useThing".into(),
            line: 4,
        }],
        relations: vec![],
        ..FileFacts::default()
    };
    index
        .replace_code_file("web", "src/Page.tsx", "b1", "tsx", false, &facts)
        .unwrap();
    assert_eq!(
        index
            .code_blobs("web")
            .unwrap()
            .get("src/Page.tsx")
            .map(String::as_str),
        Some("b1")
    );

    let pending = index.code_imports_of_root("web").unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].specifier, "./hooks");
    assert_eq!(pending[0].target, None);
    index
        .set_code_import_target(pending[0].id, Some("src/hooks.ts"), false)
        .unwrap();

    let users = index.code_importers("web", "src/hooks.ts").unwrap();
    assert_eq!(users.len(), 1);
    assert_eq!(users[0].path, "src/Page.tsx");
    assert_eq!(users[0].names, vec!["useThing", "Other"]);
    assert_eq!(
        index.code_symbols_named("Page").unwrap()[0].path,
        "src/Page.tsx"
    );
    assert_eq!(
        index.code_calls_of("web", "src/Page.tsx").unwrap()[0].callee,
        "useThing"
    );

    // Re-extracting a file replaces its rows; forgetting it removes them.
    index
        .replace_code_file(
            "web",
            "src/Page.tsx",
            "b2",
            "tsx",
            false,
            &FileFacts::default(),
        )
        .unwrap();
    assert!(index
        .code_importers("web", "src/hooks.ts")
        .unwrap()
        .is_empty());
    assert!(index.code_hubs(None, 5, false).unwrap().is_empty());
    index.remove_code_file("web", "src/Page.tsx").unwrap();
    assert!(index.code_blobs("web").unwrap().is_empty());
}

// ADR 0024: proofs are judged per environment at reindex and read by
// readiness, so they live beside their scenario and go when it goes.
#[test]
fn proofs_are_kept_per_environment_and_go_with_their_scenario() {
    let mut index = Index::in_memory().unwrap();
    let scenario = StoredMorseScenario {
        scenario: "slip-pdf".into(),
        path: "docs/pay.md".into(),
        line: 3,
        spec_id: "payroll".into(),
        pin: "a3f9c2d".into(),
        env: None,
        body: "scenario: slip-pdf".into(),
        problem: None,
        stale_by: Some(0),
        broken: None,
    };
    index.upsert_morse_scenario(&scenario).unwrap();
    let proof = |env: &str, stale: Option<usize>| StoredMorseProof {
        scenario: "slip-pdf".into(),
        env: env.into(),
        commit: "a3f9c2d".into(),
        on: "2026-09-27".into(),
        stale_by: stale,
        broken: None,
    };
    index
        .replace_morse_proofs(
            "slip-pdf",
            &[proof("local", Some(0)), proof("local-hrperf", Some(2))],
        )
        .unwrap();
    let stored = index.morse_proofs().unwrap();
    assert_eq!(stored.len(), 2);
    assert_eq!(stored[1].env, "local-hrperf");
    assert_eq!(stored[1].stale_by, Some(2));

    // Replacing is a replace, not an append.
    index
        .replace_morse_proofs("slip-pdf", &[proof("local", Some(0))])
        .unwrap();
    assert_eq!(index.morse_proofs().unwrap().len(), 1);

    index.clear_morse_scenarios_at("docs/pay.md").unwrap();
    assert!(index.morse_proofs().unwrap().is_empty());

    index.upsert_morse_scenario(&scenario).unwrap();
    index
        .replace_morse_proofs("slip-pdf", &[proof("local", None)])
        .unwrap();
    index.clear_morse_scenarios().unwrap();
    assert!(index.morse_proofs().unwrap().is_empty());
}

#[test]
fn the_first_fence_for_a_flow_wins_and_a_second_document_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let mut index = Index::open(&tmp.path().join("index.sqlite")).unwrap();
    assert!(index
        .upsert_flow_shape("register", "docs/a.md", 3, "flow: register", None)
        .unwrap());
    // A second document claiming the same flow is refused rather than
    // merged: two shapes for one diagram have no defined resolution.
    assert!(!index
        .upsert_flow_shape("register", "docs/b.md", 1, "flow: register", None)
        .unwrap());
    let stored = index.flow_shape("register").unwrap().unwrap();
    assert_eq!(stored.path, "docs/a.md");
    assert_eq!(stored.line, 3);
    assert_eq!(stored.problem, None);

    // The same document may change its mind as often as it likes.
    assert!(index
        .upsert_flow_shape(
            "register",
            "docs/a.md",
            9,
            "flow: register\nphases: []",
            None
        )
        .unwrap());
    assert_eq!(index.flow_shape("register").unwrap().unwrap().line, 9);

    // A fence that did not parse is stored with its reason, so the
    // screen can name the file and line instead of drawing nothing.
    index
        .upsert_flow_shape(
            "broken",
            "docs/c.md",
            2,
            "flow: broken",
            Some("line 4: bad"),
        )
        .unwrap();
    assert_eq!(
        index
            .flow_shape("broken")
            .unwrap()
            .unwrap()
            .problem
            .as_deref(),
        Some("line 4: bad")
    );

    assert_eq!(index.flow_shape("never-written").unwrap(), None);
    index.clear_flow_shapes().unwrap();
    assert_eq!(index.flow_shape("register").unwrap(), None);
}

#[test]
fn upsert_then_read_round_trips_every_column() {
    let mut idx = Index::in_memory().unwrap();
    let issue = sample_issue(ID, "in_progress");
    idx.upsert_issue(&issue, ".dit/issues/2026/08/xxx-issue/issue.md", "ab12")
        .unwrap();

    let got = idx.get_issue(&issue.id).unwrap().unwrap();
    assert_eq!(got.issue, issue);
    assert_eq!(got.issue.assignees, vec!["farid", "budi"]);
    assert_eq!(got.path, ".dit/issues/2026/08/xxx-issue/issue.md");
    assert_eq!(got.blob_sha, "ab12");
    assert_eq!(got.issue.id.short_ref().as_str(), "R7VN8P4");
}

#[test]
fn blocked_by_round_trips_in_file_order() {
    let mut idx = Index::in_memory().unwrap();
    let mut issue = sample_issue(ID, "todo");
    let a = IssueId::parse(OTHER).unwrap();
    let b = IssueId::parse("01K3M9ZXQ2YYYYYYYYYYYYYYYY").unwrap();
    issue.blocked_by = vec![b, a];
    idx.upsert_issue(&issue, "p", "s1").unwrap();

    let got = idx.get_issue(&issue.id).unwrap().unwrap();
    assert_eq!(
        got.issue.blocked_by,
        vec![b, a],
        "order is the file's order"
    );
    assert_eq!(got.issue, issue);

    // The list read shape sees the same blockers.
    let listed = idx
        .search(&dql(""), None, OffsetDateTime::UNIX_EPOCH)
        .unwrap();
    assert_eq!(listed[0].issue.blocked_by, vec![b, a]);

    // Clearing the list clears the side table too.
    issue.blocked_by = vec![];
    idx.upsert_issue(&issue, "p", "s2").unwrap();
    let got = idx.get_issue(&issue.id).unwrap().unwrap();
    assert!(got.issue.blocked_by.is_empty());
}

#[test]
fn recent_comments_are_newest_first_and_carry_their_issue() {
    let mut idx = Index::in_memory().unwrap();
    let issue = sample_issue(ID, "todo");
    idx.upsert_issue(&issue, "p", "s").unwrap();
    let comment = |id: &str, at: &str| Comment {
        id: IssueId::parse(id).unwrap(),
        author: "budi".into(),
        created: at.into(),
        reply_to: None,
        body: "note".into(),
    };
    idx.upsert_comment(
        &issue.id,
        &comment("01K3MA1F7XQW8N2V5RTGBCDEF0", "2026-08-16T10:00:00Z"),
    )
    .unwrap();
    idx.upsert_comment(
        &issue.id,
        &comment("01K3MA1F7XQW8N2V5RTGBCDEF1", "2026-08-17T10:00:00Z"),
    )
    .unwrap();
    // A comment whose issue was never indexed still shows up — with the
    // handle derived from its id and no title, like the activity feed.
    let orphan_issue = IssueId::parse(OTHER).unwrap();
    idx.upsert_comment(
        &orphan_issue,
        &comment("01K3MA1F7XQW8N2V5RTGBCDEF2", "2026-08-18T10:00:00Z"),
    )
    .unwrap();

    let feed = idx.recent_comments(10).unwrap();
    assert_eq!(feed.len(), 3);
    assert_eq!(feed[0].comment.created, "2026-08-18T10:00:00Z");
    assert_eq!(feed[0].issue_id, orphan_issue);
    assert_eq!(feed[0].title, "");
    assert_eq!(feed[0].number, None);
    assert_eq!(feed[1].comment.created, "2026-08-17T10:00:00Z");
    assert_eq!(feed[1].issue_id, issue.id);
    assert_eq!(feed[1].title, "Login timeout");
    assert_eq!(feed[2].comment.id.as_str(), "01K3MA1F7XQW8N2V5RTGBCDEF0");

    // The limit is honoured.
    assert_eq!(idx.recent_comments(1).unwrap().len(), 1);
}

fn sample_release(version: &str, target: Option<&str>) -> Release {
    Release {
        version: version.into(),
        status: ReleaseStatus::Planned,
        target_ref: Some(format!("release/{version}")),
        repo: Some("api".into()),
        target: target.map(str::to_owned),
        includes: vec![],
    }
}

#[test]
fn releases_round_trip_and_order_by_target_then_version() {
    let mut idx = Index::in_memory().unwrap();
    // Nothing indexed: an empty list, not an error.
    assert!(idx.releases().unwrap().is_empty());
    assert!(idx.release("v0.2.0").unwrap().is_none());

    let mut dated = sample_release("v0.2.0", Some("2026-10-01"));
    let a = IssueId::parse(ID).unwrap();
    let b = IssueId::parse(OTHER).unwrap();
    dated.includes = vec![b, a];
    idx.upsert_release(&dated, ".dit/releases/v0.2.0/release.md")
        .unwrap();
    idx.upsert_release(
        &sample_release("v0.1.0", Some("2026-09-01")),
        ".dit/releases/v0.1.0/release.md",
    )
    .unwrap();
    idx.upsert_release(
        &sample_release("v0.9.0", None),
        ".dit/releases/v0.9.0/release.md",
    )
    .unwrap();
    idx.upsert_release(
        &sample_release("v0.3.0", None),
        ".dit/releases/v0.3.0/release.md",
    )
    .unwrap();

    let got = idx.release("v0.2.0").unwrap().unwrap();
    assert_eq!(got.release, dated, "includes keep the file's order");
    assert_eq!(got.path, ".dit/releases/v0.2.0/release.md");

    // Dated releases first, soonest first; undated ones after, by version.
    let versions: Vec<String> = idx
        .releases()
        .unwrap()
        .into_iter()
        .map(|r| r.release.version)
        .collect();
    assert_eq!(versions, ["v0.1.0", "v0.2.0", "v0.3.0", "v0.9.0"]);

    // Re-upserting replaces the includes rather than appending.
    dated.includes = vec![a];
    dated.status = ReleaseStatus::Released;
    idx.upsert_release(&dated, ".dit/releases/v0.2.0/release.md")
        .unwrap();
    let got = idx.release("v0.2.0").unwrap().unwrap();
    assert_eq!(got.release.includes, vec![a]);
    assert_eq!(got.release.status, ReleaseStatus::Released);

    idx.remove_release("v0.2.0").unwrap();
    assert!(idx.release("v0.2.0").unwrap().is_none());
    assert_eq!(idx.releases().unwrap().len(), 3);

    // A state wipe clears releases with the issues.
    idx.wipe_state().unwrap();
    assert!(idx.releases().unwrap().is_empty());
}

#[test]
fn upsert_replaces_sets_and_keeps_fts_in_sync() {
    let mut idx = Index::in_memory().unwrap();
    let id = IssueId::parse(ID).unwrap();
    let mut issue = sample_issue(ID, "todo");
    idx.upsert_issue(&issue, "p", "s1").unwrap();

    // Retitle to words absent from the old title, clear labels, change
    // assignees.
    issue.title = "Session drops on slow networks".into();
    issue.labels = vec![];
    issue.assignees = vec!["budi".into()];
    idx.upsert_issue(&issue, "p", "s2").unwrap();

    let got = idx.get_issue(&id).unwrap().unwrap();
    assert_eq!(got.issue.title, "Session drops on slow networks");
    assert!(got.issue.labels.is_empty());
    assert_eq!(got.issue.assignees, vec!["budi"]);

    // FTS must reflect the newest title only — external-content FTS
    // drifts silently if the delete half of the update is skipped.
    assert!(idx.fts_integrity_ok());
    let hits = idx
        .search(&dql("title ~ session"), None, OffsetDateTime::UNIX_EPOCH)
        .unwrap();
    assert_eq!(hits.len(), 1);
    let stale = idx
        .search(&dql("title ~ login"), None, OffsetDateTime::UNIX_EPOCH)
        .unwrap();
    assert_eq!(stale.len(), 0, "old title text must leave the FTS index");
}

#[test]
fn remove_issue_drops_the_row_and_its_sets() {
    let mut idx = Index::in_memory().unwrap();
    let issue = sample_issue(ID, "todo");
    idx.upsert_issue(&issue, "p", "s").unwrap();
    idx.remove_issue(&issue.id).unwrap();
    assert!(idx.get_issue(&issue.id).unwrap().is_none());
    assert!(idx
        .list_issues(&Compiled {
            where_sql: "1=1".into(),
            params: vec![],
            order_sql: "".into(),
            limit: None,
        })
        .unwrap()
        .is_empty());
}

#[test]
fn dql_filters_and_orders_through_bound_parameters() {
    let mut idx = Index::in_memory().unwrap();
    for (id, status, est) in [
        (ID, "todo", 3u32),
        (OTHER, "done", 8),
        (ID, "in_progress", 1),
    ] {
        if id == ID && status == "in_progress" {
            // Third distinct id: reuse the shape with a different tail.
        }
        let _ = (id, status, est);
    }
    let cases = [
        ("01K3M9ZXQ2R7VN8P4TDBCEFGHJ", "todo", 3u32),
        ("01K3M9ZXQ2ZZZZZZZZZZZZZZZZ", "done", 8),
        ("01K3M9ZXQ2R7VN8P4TDBCEFFFF", "in_progress", 1),
    ];
    for (id, status, est) in cases {
        let mut issue = sample_issue(id, status);
        issue.estimate = Some(est);
        idx.upsert_issue(&issue, "p", "s").unwrap();
    }

    let hits = idx
        .search(
            &dql("status != done AND estimate >= 1 ORDER BY estimate DESC"),
            None,
            OffsetDateTime::UNIX_EPOCH,
        )
        .unwrap();
    let ests: Vec<u32> = hits.iter().filter_map(|h| h.issue.estimate).collect();
    assert_eq!(ests, vec![3, 1], "ordered by estimate DESC, done excluded");
}

#[test]
fn assignee_and_label_queries_go_through_the_side_tables() {
    let mut idx = Index::in_memory().unwrap();
    let mut a = sample_issue(ID, "todo");
    a.assignees = vec!["budi".into()];
    a.labels = vec!["auth".into()];
    let mut b = sample_issue(OTHER, "todo");
    b.assignees = vec!["farid".into()];
    b.labels = vec!["api".into()];
    idx.upsert_issue(&a, "a", "s").unwrap();
    idx.upsert_issue(&b, "b", "s").unwrap();

    let hits = idx
        .search(
            &dql("assignee = budi OR label = api"),
            None,
            OffsetDateTime::UNIX_EPOCH,
        )
        .unwrap();
    assert_eq!(hits.len(), 2, "each issue matches its own condition");

    let hits = idx
        .search(&dql("label IN (auth)"), None, OffsetDateTime::UNIX_EPOCH)
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].issue.id.as_str(), ID);
}

#[test]
fn full_text_search_finds_body_text_and_phrases_stay_safe() {
    let mut idx = Index::in_memory().unwrap();
    let mut a = sample_issue(ID, "todo");
    a.body = "The session cookie expires too early on 3G.".into();
    let mut b = sample_issue(OTHER, "todo");
    b.title = "Printer jams".into();
    b.body = "Hardware.".into();
    idx.upsert_issue(&a, "a", "s").unwrap();
    idx.upsert_issue(&b, "b", "s").unwrap();

    let hits = idx
        .search(&dql("body ~ session"), None, OffsetDateTime::UNIX_EPOCH)
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].issue.id.as_str(), ID);

    // FTS operators in user text must be treated as literal words.
    let hits = idx
        .search(
            &dql("body ~ \"session OR NEAR(a b)\""),
            None,
            OffsetDateTime::UNIX_EPOCH,
        )
        .unwrap();
    assert!(hits.is_empty());
}

#[test]
fn comments_round_trip_and_sort_oldest_first() {
    let mut idx = Index::in_memory().unwrap();
    let issue = sample_issue(ID, "todo");
    idx.upsert_issue(&issue, "p", "s").unwrap();
    let early = Comment {
        id: IssueId::parse("01K3MA1F7XQW8N2V5RTGBCDEFH").unwrap(),
        author: "farid".into(),
        created: "2026-08-16T10:00:00Z".into(),
        reply_to: None,
        body: "reproduced".into(),
    };
    let late = Comment {
        id: IssueId::parse("01K3MA1F7XZZZZZZZZZZZZZZZZ").unwrap(),
        author: "budi".into(),
        created: "2026-08-16T11:00:00Z".into(),
        reply_to: None,
        body: "same here".into(),
    };
    // Insert late first: read order must not follow insert order.
    idx.upsert_comment(&issue.id, &late).unwrap();
    idx.upsert_comment(&issue.id, &early).unwrap();

    let comments = idx.comments_for(&issue.id).unwrap();
    assert_eq!(comments.len(), 2);
    assert_eq!(comments[0].body, "reproduced");
    assert_eq!(comments[1].body, "same here");

    idx.remove_comment(&late.id).unwrap();
    assert_eq!(idx.comments_for(&issue.id).unwrap().len(), 1);
}

#[test]
fn activity_pages_newest_first_and_hands_back_a_cursor() {
    let mut idx = Index::in_memory().unwrap();
    for n in 1..=5 {
        idx.record_field_events(&[event(
            "status",
            Some("todo"),
            Some("in_progress"),
            &format!("c{n}"),
            &format!("c{}", n - 1),
        )])
        .unwrap();
    }

    let first = idx.activity(None, 2).unwrap();
    assert_eq!(first.len(), 2);
    // Newest first: a feed reads downward from now.
    assert!(first[0].seq > first[1].seq);

    let cursor = first[1].seq;
    let second = idx.activity(Some(cursor), 2).unwrap();
    assert_eq!(second.len(), 2);
    assert!(second[0].seq < cursor);

    // The whole history is reachable by walking the cursor.
    let all = idx.activity(None, 100).unwrap();
    assert_eq!(all.len(), 5);
}

#[test]
fn the_histogram_counts_events_per_day() {
    let mut idx = Index::in_memory().unwrap();
    let mut at = |ts: &str, commit: &str| {
        let mut e = event("status", Some("todo"), Some("done"), commit, "");
        e.ts = ts.into();
        idx.record_field_events(&[e]).unwrap();
    };
    at("2026-09-01T09:00:00Z", "c1");
    at("2026-09-01T23:59:59Z", "c2");
    at("2026-09-03T10:00:00Z", "c3");

    let days = idx.activity_days("2026-09-01").unwrap();
    assert_eq!(
        days,
        vec![
            DayCount {
                day: "2026-09-01".into(),
                count: 2
            },
            DayCount {
                day: "2026-09-03".into(),
                count: 1
            },
        ]
    );

    // The window is a floor, not a filter on everything.
    assert_eq!(idx.activity_days("2026-09-02").unwrap().len(), 1);
}

#[test]
fn status_as_of_reads_the_board_at_a_point_in_history() {
    let mut idx = Index::in_memory().unwrap();
    let one = "01K3M9ZXQ2R7VN8P4TDBCEFGHJ";
    let two = "01K3M5QQQQ0000000000ZZZZZZ";
    let mut push = |issue: &str, old: Option<&str>, new: &str, commit: &str| {
        let mut e = event("status", old, Some(new), commit, "");
        e.issue_id = issue.into();
        idx.record_field_events(&[e]).unwrap();
    };
    push(one, None, "todo", "c1");
    push(two, None, "todo", "c2");
    push(one, Some("todo"), "in_progress", "c3");
    push(one, Some("in_progress"), "done", "c4");

    // After the second commit only two issues exist, both todo.
    let early = idx.status_as_of(2).unwrap();
    assert_eq!(early.len(), 2);
    assert_eq!(early.iter().filter(|(_, s)| s == "todo").count(), 2);

    // After the third, one has moved on.
    let mid: Vec<_> = idx.status_as_of(3).unwrap();
    assert_eq!(
        mid.iter()
            .find(|(id, _)| id == one)
            .map(|(_, s)| s.as_str()),
        Some("in_progress")
    );

    // Before anything happened, the board is empty — issues that were
    // not yet born must not appear.
    assert!(idx.status_as_of(0).unwrap().is_empty());
}

#[test]
fn status_as_of_ignores_derived_events() {
    // §14.3: mixing `file` and `derived` into one status timeline applies
    // last-writer-wins, which is not how effective status is resolved.
    let mut idx = Index::in_memory().unwrap();
    let mut file = event("status", None, Some("todo"), "c1", "");
    file.source = EventSource::File;
    let mut derived = event("status", Some("todo"), Some("done"), "c2", "");
    derived.source = EventSource::Derived;
    idx.record_field_events(&[file, derived]).unwrap();

    let board = idx.status_as_of(99).unwrap();
    assert_eq!(board.len(), 1);
    assert_eq!(board[0].1, "todo");
}

#[test]
fn changes_since_counts_what_a_person_would_call_progress() {
    let mut idx = Index::in_memory().unwrap();
    let old_issue = "01K3M9ZXQ2R7VN8P4TDBCEFGHJ";
    let new_issue = "01K3M5QQQQ0000000000ZZZZZZ";
    let mut push = |issue: &str, field: &str, old: Option<&str>, new: &str, commit: &str| {
        let mut e = event(field, old, Some(new), commit, "");
        e.issue_id = issue.into();
        idx.record_field_events(&[e]).unwrap();
    };
    push(old_issue, "status", None, "todo", "c1"); // seq 1 — before the cutoff
    push(old_issue, "status", Some("todo"), "done", "c2"); // seq 2
    push(old_issue, "priority", Some("p2"), "p1", "c3"); // seq 3
    push(new_issue, "status", None, "todo", "c4"); // seq 4 — born after

    let since = idx.changes_since(1, &["done".to_string()]).unwrap();
    assert_eq!(since.touched, 2);
    assert_eq!(
        since.created, 1,
        "only the issue whose first event is later"
    );
    assert_eq!(since.finished, 1);
    assert_eq!(since.reprioritized, 1);

    // From the very beginning, everything counts as new.
    let all = idx.changes_since(0, &["done".to_string()]).unwrap();
    assert_eq!(all.created, 2);
}

#[test]
fn last_seq_before_day_is_the_history_position_a_date_range_starts_from() {
    let mut idx = Index::in_memory().unwrap();
    assert_eq!(
        idx.last_seq_before_day("2026-08-15").unwrap(),
        0,
        "empty history"
    );
    let at = |ts: &str, commit: &str, parent: &str| FieldEvent {
        ts: ts.into(),
        ..event("status", None, Some("todo"), commit, parent)
    };
    idx.record_field_events(&[
        at("2026-08-01T09:00:00Z", "c1", ""),
        at("2026-08-15T00:30:00Z", "c2", "c1"),
        at("2026-08-16T10:00:00Z", "c3", "c2"),
    ])
    .unwrap();
    // Nothing before the first day: the whole history is inside the range.
    assert_eq!(idx.last_seq_before_day("2026-08-01").unwrap(), 0);
    // An event on the range's first day is inside the range, not before it.
    assert_eq!(idx.last_seq_before_day("2026-08-15").unwrap(), 1);
    assert_eq!(idx.last_seq_before_day("2026-08-16").unwrap(), 2);
    assert_eq!(idx.last_seq_before_day("2026-09-01").unwrap(), 3);
}

#[test]
fn max_event_seq_reports_the_end_of_history() {
    let mut idx = Index::in_memory().unwrap();
    assert_eq!(idx.max_event_seq().unwrap(), 0);
    idx.record_field_events(&[event("status", None, Some("todo"), "c1", "")])
        .unwrap();
    assert_eq!(idx.max_event_seq().unwrap(), 1);
}

#[test]
fn field_events_are_ordered_by_seq_and_survive_a_rerun() {
    let mut idx = Index::in_memory().unwrap();
    let id = IssueId::parse(ID).unwrap();
    let first = event("status", Some("todo"), Some("in_progress"), "c2", "c1");
    let second = event("status", Some("in_progress"), Some("done"), "c3", "c2");

    let inserted = idx.record_field_events(&[first.clone(), second]).unwrap();
    assert_eq!(inserted, 2);

    // The same backfill again: nothing new, no duplicates, same seqs.
    assert_eq!(idx.record_field_events(&[first]).unwrap(), 0);
    let events = idx.field_events(&id, None).unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].new_value.as_deref(), Some("in_progress"));
    assert_eq!(events[1].new_value.as_deref(), Some("done"));
    assert!(events[0].seq < events[1].seq);

    // New commits continue after the existing ones.
    idx.record_field_events(&[event("priority", Some("p1"), Some("p0"), "c4", "c3")])
        .unwrap();
    let events = idx.field_events(&id, None).unwrap();
    assert_eq!(events.len(), 3);
    assert!(events[2].seq > events[1].seq);
    assert_eq!(idx.field_events(&id, Some("status")).unwrap().len(), 2);
}

#[test]
fn an_empty_parent_sha_cannot_duplicate_on_a_rerun() {
    // The stored default is '' precisely because NULL parents are
    // considered distinct by SQLite's uniqueness check and would double
    // the history on every backfill re-run.
    let mut idx = Index::in_memory().unwrap();
    let e = FieldEvent {
        parent_sha: String::new(),
        ..event("status", Some("todo"), Some("done"), "c9", "ignored")
    };
    idx.record_field_events(std::slice::from_ref(&e)).unwrap();
    assert_eq!(idx.record_field_events(&[e]).unwrap(), 0);
}

#[test]
fn watermarks_persist_and_wipe_clears_everything() {
    let mut idx = Index::in_memory().unwrap();
    idx.set_watermark("history_head", "abc123").unwrap();
    assert_eq!(
        idx.watermark("history_head").unwrap().as_deref(),
        Some("abc123")
    );
    assert_eq!(idx.watermark("missing").unwrap(), None);

    let issue = sample_issue(ID, "todo");
    idx.upsert_issue(&issue, "p", "s").unwrap();
    idx.record_field_events(&[event("status", None, Some("todo"), "c1", "")])
        .unwrap();
    idx.wipe().unwrap();
    assert_eq!(idx.watermark("history_head").unwrap(), None);
    assert!(idx.get_issue(&issue.id).unwrap().is_none());
    assert_eq!(idx.field_events(&issue.id, None).unwrap().len(), 0);
    assert!(idx.fts_integrity_ok());
}

#[test]
fn open_creates_parent_directories_and_a_real_file() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("nested/deeper/index.sqlite");
    let mut idx = Index::open(&db).unwrap();
    let issue = sample_issue(ID, "todo");
    idx.upsert_issue(&issue, "p", "s").unwrap();
    assert!(db.exists());
    // Reopening sees the same data — it is a real file, not a memory toy.
    let reopened = Index::open(&db).unwrap();
    assert!(reopened.get_issue(&issue.id).unwrap().is_some());
}

#[test]
fn all_blobs_supports_incremental_sync() {
    let mut idx = Index::in_memory().unwrap();
    let a = sample_issue(ID, "todo");
    let b = sample_issue(OTHER, "todo");
    idx.upsert_issue(&a, "a.md", "sha-a").unwrap();
    idx.upsert_issue(&b, "b.md", "sha-b").unwrap();
    let blobs = idx.all_blobs().unwrap();
    assert_eq!(blobs.len(), 2);
    assert!(blobs.contains(&(OTHER.to_owned(), "b.md".into(), "sha-b".into())));
}

#[test]
fn wipe_state_clears_issues_but_keeps_history_and_watermarks() {
    let mut idx = Index::in_memory().unwrap();
    let issue = sample_issue(ID, "todo");
    idx.upsert_issue(&issue, "p", "s").unwrap();
    idx.record_field_events(&[event("status", Some("todo"), Some("done"), "c1", "")])
        .unwrap();
    idx.set_watermark("events", "c1").unwrap();

    idx.wipe_state().unwrap();

    assert!(idx.get_issue(&issue.id).unwrap().is_none());
    // The expensive half of a rebuild survives a state-only refresh.
    assert_eq!(idx.field_events(&issue.id, None).unwrap().len(), 1);
    assert_eq!(idx.watermark("events").unwrap().as_deref(), Some("c1"));
}

#[test]
fn number_round_trips_through_upsert_and_both_read_shapes() {
    let mut idx = Index::in_memory().unwrap();
    let mut numbered = sample_issue(ID, "todo");
    numbered.number = Some(12);
    idx.upsert_issue(&numbered, "p", "s").unwrap();

    assert_eq!(
        idx.get_issue(&numbered.id).unwrap().unwrap().issue.number,
        Some(12)
    );
    // The list shape reads `number` through the offset mapper.
    let all = idx
        .search(&dql(""), None, OffsetDateTime::UNIX_EPOCH)
        .unwrap();
    assert!(all.iter().any(|i| i.issue.number == Some(12)), "{all:?}");

    // And DQL can select on it (SQLite compares INTEGER to REAL 12.0 fine).
    let by_number = idx
        .search(&dql("number = 12"), None, OffsetDateTime::UNIX_EPOCH)
        .unwrap();
    assert_eq!(by_number.len(), 1);
    assert_eq!(by_number[0].issue.number, Some(12));

    // max_number drives the next `numbering: local` assignment.
    assert_eq!(idx.max_number().unwrap(), Some(12));
}

#[test]
fn unnumbered_count_counts_exactly_the_backfillable_set() {
    let mut idx = Index::in_memory().unwrap();
    let mut numbered = sample_issue(ID, "todo");
    numbered.number = Some(4);
    idx.upsert_issue(&numbered, "p", "s").unwrap();
    idx.upsert_issue(&sample_issue(OTHER, "todo"), "q", "s")
        .unwrap();

    assert_eq!(idx.unnumbered_count().unwrap(), 1);

    let mut legacy = sample_issue(OTHER, "done");
    legacy.number = Some(5);
    idx.upsert_issue(&legacy, "q", "s").unwrap();
    assert_eq!(
        idx.unnumbered_count().unwrap(),
        0,
        "a backfilled issue leaves the set"
    );
}

#[test]
fn max_number_is_none_when_nothing_is_numbered() {
    let mut idx = Index::in_memory().unwrap();
    idx.upsert_issue(&sample_issue(ID, "todo"), "p", "s")
        .unwrap();
    assert_eq!(idx.max_number().unwrap(), None);
}

#[test]
fn duplicate_numbers_are_reported_with_their_holders() {
    let mut idx = Index::in_memory().unwrap();
    let mut a = sample_issue(ID, "todo");
    a.number = Some(12);
    let mut b = sample_issue(OTHER, "todo");
    b.number = Some(12);
    let mut c = sample_issue("01K3M9ZXQ2R7VN8P4TDBCEFGHK", "todo");
    c.number = Some(13);
    idx.upsert_issue(&a, "a", "sa").unwrap();
    idx.upsert_issue(&b, "b", "sb").unwrap();
    idx.upsert_issue(&c, "c", "sc").unwrap();

    let dupes = idx.duplicate_numbers().unwrap();
    assert_eq!(dupes.len(), 1, "{dupes:?}");
    assert_eq!(dupes[0].0, 12);
    assert_eq!(dupes[0].1.len(), 2);

    let holders = idx.issues_with_number(12).unwrap();
    assert_eq!(holders.len(), 2);
    assert!(holders.iter().all(|h| h.issue.number == Some(12)));
}

#[test]
fn an_index_from_an_older_schema_is_dropped_and_rebuilt() {
    // Simulate a `.dit-cache` written before the `number` column: stamp it
    // with the old version and a table shape this binary no longer makes.
    let file = tempfile::NamedTempFile::new().unwrap();
    let old = rusqlite::Connection::open(file.path()).unwrap();
    old.execute_batch(
        "CREATE TABLE issues (id TEXT PRIMARY KEY, path TEXT, blob_sha TEXT, short_ref TEXT, \
         title TEXT, type TEXT, status TEXT, priority TEXT, reporter TEXT, epic TEXT, \
         estimate INTEGER, sprint TEXT, due TEXT, created TEXT, updated TEXT, body TEXT);
         PRAGMA user_version = 1;",
    )
    .unwrap();
    drop(old);

    // Opening with this binary silently rebuilds the schema.
    let idx = Index::open(file.path()).unwrap();
    assert!(idx.max_number().is_ok());
}

#[test]
fn an_unstamped_index_from_a_pre_versioning_binary_is_rebuilt_too() {
    // The pilot case: a `.dit-cache` written before `user_version`
    // existed at all — old tables present, version stamp 0. Opening it
    // must rebuild, not adopt the stale columns and stamp them current.
    let file = tempfile::NamedTempFile::new().unwrap();
    let old = rusqlite::Connection::open(file.path()).unwrap();
    old.execute_batch(
        "CREATE TABLE issues (id TEXT PRIMARY KEY, path TEXT, blob_sha TEXT, short_ref TEXT, \
         title TEXT, type TEXT, status TEXT, priority TEXT, reporter TEXT, epic TEXT, \
         estimate INTEGER, sprint TEXT, due TEXT, created TEXT, updated TEXT, body TEXT);",
    )
    .unwrap();
    drop(old);

    // The failure this guards against is on the write path, not open:
    // adopting the old table makes every numbered upsert fail with
    // "table issues has no column named number".
    let mut idx = Index::open(file.path()).unwrap();
    let mut issue = sample_issue(ID, "todo");
    issue.number = Some(7);
    idx.upsert_issue(&issue, "p", "s").unwrap();
    assert_eq!(idx.max_number().unwrap(), Some(7));
}

#[test]
fn a_falsely_stamped_index_is_detected_by_shape_not_stamp() {
    // What a buggy open leaves behind: old tables carrying today's
    // version stamp. The stamp says current; the missing column says
    // otherwise — the probe must win.
    let file = tempfile::NamedTempFile::new().unwrap();
    let old = rusqlite::Connection::open(file.path()).unwrap();
    old.execute_batch(
        "CREATE TABLE issues (id TEXT PRIMARY KEY, path TEXT, blob_sha TEXT, short_ref TEXT, \
         title TEXT, type TEXT, status TEXT, priority TEXT, reporter TEXT, epic TEXT, \
         estimate INTEGER, sprint TEXT, due TEXT, created TEXT, updated TEXT, body TEXT);
         PRAGMA user_version = 2;",
    )
    .unwrap();
    drop(old);

    let mut idx = Index::open(file.path()).unwrap();
    let mut issue = sample_issue(ID, "todo");
    issue.number = Some(3);
    idx.upsert_issue(&issue, "p", "s").unwrap();
    assert_eq!(idx.max_number().unwrap(), Some(3));
}

// ---------------------------------------------------------------------------
// Wiki links (ADR 0033): derived from bodies, comments and doc pages
// ---------------------------------------------------------------------------

fn with_body(id: &str, body: &str) -> Issue {
    let mut issue = sample_issue(id, "todo");
    issue.body = body.into();
    issue
}

fn targets(links: &[StoredLink]) -> Vec<&str> {
    links.iter().map(|l| l.target.as_str()).collect()
}

#[test]
fn an_issue_body_s_links_are_indexed_and_replaced_with_it() {
    let mut idx = Index::in_memory().unwrap();
    let issue = with_body(ID, "Depends on [[MCZTEC0]], see [[docs/flows/auth]].");
    idx.upsert_issue(&issue, "p", "s").unwrap();
    assert_eq!(
        targets(&idx.links_from_issue(&issue.id).unwrap()),
        ["MCZTEC0", "docs/flows/auth"]
    );

    let issue = with_body(ID, "Only [[TF8QWTJ]] now; `[[MCZTEC0]]` is an example.");
    idx.upsert_issue(&issue, "p", "s").unwrap();
    assert_eq!(
        targets(&idx.links_from_issue(&issue.id).unwrap()),
        ["TF8QWTJ"]
    );
}

#[test]
fn links_to_an_issue_come_from_bodies_comments_and_pages() {
    let mut idx = Index::in_memory().unwrap();
    let issue = with_body(ID, "Blocked until [[MCZTEC0]] lands.");
    idx.upsert_issue(&issue, "p", "s").unwrap();
    let comment_id = IssueId::parse("01K3MA1F7XQW8N2V5RTGBCDEFH").unwrap();
    idx.upsert_comment(
        &issue.id,
        &Comment {
            id: comment_id,
            author: "farid".into(),
            created: "2026-10-04T10:00:00Z".into(),
            reply_to: None,
            body: "Same root cause as [[MCZTEC0]].".into(),
        },
    )
    .unwrap();
    idx.replace_doc_links("docs/guides/login.md", &["MCZTEC0".to_owned()])
        .unwrap();

    let into = idx.links_to("MCZTEC0").unwrap();
    let mut seen: Vec<(LinkSource, &str, Option<&str>)> = into
        .iter()
        .map(|l| (l.source_kind, l.source.as_str(), l.issue_id.as_deref()))
        .collect();
    seen.sort();
    assert_eq!(
        seen,
        [
            (LinkSource::Issue, ID, Some(ID)),
            (LinkSource::Comment, comment_id.as_str(), Some(ID)),
            (LinkSource::Doc, "docs/guides/login.md", None),
        ]
    );
    // A comment's links count as links the issue makes.
    assert_eq!(
        targets(&idx.links_from_issue(&issue.id).unwrap()),
        ["MCZTEC0", "MCZTEC0"]
    );
}

#[test]
fn removing_a_source_removes_its_links() {
    let mut idx = Index::in_memory().unwrap();
    let issue = with_body(ID, "[[MCZTEC0]]");
    idx.upsert_issue(&issue, "p", "s").unwrap();
    let comment_id = IssueId::parse("01K3MA1F7XQW8N2V5RTGBCDEFH").unwrap();
    idx.upsert_comment(
        &issue.id,
        &Comment {
            id: comment_id,
            author: "farid".into(),
            created: "2026-10-04T10:00:00Z".into(),
            reply_to: None,
            body: "[[MCZTEC0]]".into(),
        },
    )
    .unwrap();
    idx.replace_doc_links("docs/a.md", &["MCZTEC0".to_owned()])
        .unwrap();

    idx.remove_comment(&comment_id).unwrap();
    idx.remove_doc_links("docs/a.md").unwrap();
    assert_eq!(idx.links_to("MCZTEC0").unwrap().len(), 1);
    idx.remove_issue(&issue.id).unwrap();
    assert!(idx.links_to("MCZTEC0").unwrap().is_empty());
}

#[test]
fn every_rebuild_starts_the_links_over() {
    let mut idx = Index::in_memory().unwrap();
    idx.upsert_issue(&with_body(ID, "[[MCZTEC0]]"), "p", "s")
        .unwrap();
    idx.replace_doc_links("docs/a.md", &["MCZTEC0".to_owned()])
        .unwrap();
    idx.wipe_state().unwrap();
    assert!(idx.links_to("MCZTEC0").unwrap().is_empty());

    idx.upsert_issue(&with_body(ID, "[[MCZTEC0]]"), "p", "s")
        .unwrap();
    idx.wipe().unwrap();
    assert!(idx.links_to("MCZTEC0").unwrap().is_empty());
}

// ---------------------------------------------------------------------------
// Relations (ADR 0033): the dependency edges, an epic's children, statuses
// ---------------------------------------------------------------------------

const A: &str = "01K3MB00000000000000000001";
const B: &str = "01K3MB00000000000000000002";
const C: &str = "01K3MB00000000000000000003";

#[test]
fn every_dependency_edge_is_listed_with_its_kind() {
    let mut idx = Index::in_memory().unwrap();
    let mut a = sample_issue(A, "todo");
    a.blocked_by = vec![IssueId::parse(B).unwrap()];
    a.fed_by = vec![IssueId::parse(C).unwrap()];
    idx.upsert_issue(&a, "a", "s").unwrap();
    idx.upsert_issue(&sample_issue(B, "done"), "b", "s")
        .unwrap();

    let mut edges: Vec<(String, String, DependencyKind)> = idx
        .dependency_edges()
        .unwrap()
        .into_iter()
        .map(|e| (e.issue, e.on, e.kind))
        .collect();
    edges.sort();
    assert_eq!(
        edges,
        [
            (A.to_owned(), B.to_owned(), DependencyKind::BlockedBy),
            (A.to_owned(), C.to_owned(), DependencyKind::FedBy),
        ]
    );
}

#[test]
fn an_epic_s_children_are_the_issues_that_name_it() {
    let mut idx = Index::in_memory().unwrap();
    idx.upsert_issue(&sample_issue(A, "todo"), "a", "s")
        .unwrap();
    for id in [B, C] {
        let mut child = sample_issue(id, "todo");
        child.epic = Some(IssueId::parse(A).unwrap());
        idx.upsert_issue(&child, id, "s").unwrap();
    }
    let children: Vec<String> = idx
        .epic_children(&IssueId::parse(A).unwrap())
        .unwrap()
        .iter()
        .map(|id| id.as_str().to_owned())
        .collect();
    assert_eq!(children, [B, C]);
    assert!(idx
        .epic_children(&IssueId::parse(B).unwrap())
        .unwrap()
        .is_empty());
}

#[test]
fn every_issue_s_status_is_one_read() {
    let mut idx = Index::in_memory().unwrap();
    idx.upsert_issue(&sample_issue(A, "todo"), "a", "s")
        .unwrap();
    idx.upsert_issue(&sample_issue(B, "done"), "b", "s")
        .unwrap();
    let mut statuses: Vec<(String, String)> = idx
        .issue_statuses()
        .unwrap()
        .into_iter()
        .map(|(id, s)| (id.as_str().to_owned(), s))
        .collect();
    statuses.sort();
    assert_eq!(
        statuses,
        [
            (A.to_owned(), "todo".to_owned()),
            (B.to_owned(), "done".to_owned())
        ]
    );
}

// ---------------------------------------------------------------------------
// Every issue, without the page a person reads
// ---------------------------------------------------------------------------

#[test]
fn all_issues_is_unbounded_where_a_listing_pages() {
    let mut idx = Index::in_memory().unwrap();
    let total = DEFAULT_LIMIT as usize + 1;
    for n in 0..total {
        let id = format!("01K3MC{n:020}");
        idx.upsert_issue(&sample_issue(&id, "todo"), &id, "s")
            .unwrap();
    }
    let listed = idx
        .list_issues(&dit_query::compile_str("", None, OffsetDateTime::now_utc()).unwrap())
        .unwrap();
    assert_eq!(listed.len(), DEFAULT_LIMIT as usize, "a listing is a page");
    assert_eq!(
        idx.all_issues().unwrap().len(),
        total,
        "every issue, past the page"
    );
}

#[test]
fn a_count_ignores_the_page_and_a_page_reaches_past_the_first() {
    let mut idx = Index::in_memory().unwrap();
    let total = DEFAULT_LIMIT as usize + 3;
    for n in 0..total {
        let id = format!("01K3MD{n:020}");
        idx.upsert_issue(&sample_issue(&id, "todo"), &id, "s")
            .unwrap();
    }
    let everything = dit_query::compile_str("", None, OffsetDateTime::now_utc()).unwrap();
    assert_eq!(idx.count_issues(&everything).unwrap(), total);
    let limited = dit_query::compile_str("LIMIT 5", None, OffsetDateTime::now_utc()).unwrap();
    assert_eq!(
        idx.count_issues(&limited).unwrap(),
        total,
        "a count is of matches, not of a page"
    );

    let tail = idx.issues_page(&everything, DEFAULT_LIMIT, 10).unwrap();
    assert_eq!(tail.len(), 3, "the page after the first 500");
    let all = idx.all_issues().unwrap();
    assert_eq!(
        tail.iter().map(|h| h.issue.id).collect::<Vec<_>>(),
        all[DEFAULT_LIMIT as usize..]
            .iter()
            .map(|h| h.issue.id)
            .collect::<Vec<_>>(),
        "pages follow the same order as the whole"
    );
}

/// Found in CI: `dit wait` failed with "database is locked" while another
/// session wrote to the shared index. A write transaction that began as a
/// reader cannot wait for a writer that commits in between — SQLite answers
/// busy at once, `busy_timeout` notwithstanding. A writer must take the
/// lock when it begins, and so simply wait its turn.
#[test]
fn a_write_waits_for_another_process_writing_instead_of_failing_busy() {
    let file = tempfile::NamedTempFile::new().unwrap();
    drop(Index::open(file.path()).unwrap());
    let mut index = Index::open(file.path()).unwrap();

    let (holding, held) = std::sync::mpsc::channel();
    let path = file.path().to_owned();
    let other = std::thread::spawn(move || {
        let conn = rusqlite::Connection::open(path).unwrap();
        conn.execute_batch(
            "BEGIN IMMEDIATE; INSERT INTO field_events \
             (seq, issue_id, field, author, commit_sha, ts, source) \
             VALUES (1000, 'X', 'status', 'other', 'c0', 't', 'file');",
        )
        .unwrap();
        holding.send(()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(400));
        conn.execute_batch("COMMIT;").unwrap();
    });
    held.recv().unwrap();

    let landed = index.record_field_events(&[event("status", None, Some("done"), "c1", "c0")]);
    other.join().unwrap();
    assert_eq!(
        landed.unwrap(),
        1,
        "the write waited for the other process and landed"
    );
}

/// A rebuild wipes and refills the tables while other processes read them.
/// Seen half way, the index has lost most issues: lookups by number fail.
#[test]
fn a_reader_sees_the_previous_index_until_a_rebuild_is_published() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let mut writer = Index::open(file.path()).unwrap();
    let mut held = sample_issue(ID, "todo");
    held.number = Some(7);
    writer
        .upsert_issue(&held, "issues/a/README.md", "a")
        .unwrap();
    let reader = Index::open(file.path()).unwrap();

    writer.begin().unwrap();
    writer.wipe_state().unwrap();
    assert_eq!(reader.issues_with_number(7).unwrap().len(), 1);
    // An index method's own transaction nests inside the rebuild.
    writer
        .upsert_issue(&held, "issues/a/README.md", "a")
        .unwrap();
    assert_eq!(reader.issues_with_number(7).unwrap().len(), 1);
    writer.commit().unwrap();
    assert_eq!(reader.issues_with_number(7).unwrap().len(), 1);

    writer.begin().unwrap();
    writer.wipe_state().unwrap();
    writer.rollback().unwrap();
    assert_eq!(writer.issues_with_number(7).unwrap().len(), 1);
}

// ---------------------------------------------------------------------------
// The authored AI context (ADR 0041): kept as written, its pages are links
// ---------------------------------------------------------------------------

const BLOCK: &str = "ai_context:\n  version: 1\n  summary: Drafts come back\n  docs:\n    \
    - docs/flows/auth.md\n    - docs/decisions/retention.md\n  owner: ani";

#[test]
fn an_ai_context_is_stored_as_written_and_read_back_by_every_read() {
    let mut idx = Index::in_memory().unwrap();
    // An invalid block too: judging it is not the index's work.
    for block in [BLOCK, "ai_context: 7", "ai_context:\n  version: 9"] {
        let mut issue = sample_issue(ID, "todo");
        issue.ai_context = Some(block.into());
        idx.upsert_issue(&issue, "p", "s").unwrap();
        assert_eq!(idx.get_issue(&issue.id).unwrap().unwrap().issue, issue);
        assert_eq!(idx.all_issues().unwrap()[0].issue, issue);
    }
}

#[test]
fn the_pages_of_an_ai_context_are_links_of_its_issue() {
    let mut idx = Index::in_memory().unwrap();
    // The body names one of them already, in the other spelling.
    let mut issue = with_body(ID, "See [[docs/flows/auth]] and [[MCZTEC0]].");
    issue.ai_context = Some(BLOCK.into());
    idx.upsert_issue(&issue, "p", "s").unwrap();
    assert_eq!(
        targets(&idx.links_from_issue(&issue.id).unwrap()),
        ["docs/flows/auth", "MCZTEC0", "docs/decisions/retention.md"]
    );

    // A block that is not one says nothing.
    issue.ai_context = Some(BLOCK.replace("version: 1", "version: 2"));
    idx.upsert_issue(&issue, "p", "s").unwrap();
    assert_eq!(
        targets(&idx.links_from_issue(&issue.id).unwrap()),
        ["docs/flows/auth", "MCZTEC0"]
    );
}

#[test]
fn an_index_from_before_the_ai_context_is_rebuilt() {
    let file = tempfile::NamedTempFile::new().unwrap();
    let mut old = Index::open(file.path()).unwrap();
    old.upsert_issue(&sample_issue(ID, "todo"), "p", "s")
        .unwrap();
    old.conn.pragma_update(None, "user_version", 14).unwrap();
    drop(old);

    // Its rows never held the block, so keeping them would hide it.
    let idx = Index::open(file.path()).unwrap();
    assert!(idx.all_issues().unwrap().is_empty());
}
