//! The context page: what one budgeted read of an issue says, what it leaves
//! out, and which commit it describes.

use dit_core::{
    ContextRequest, Dit, DitError, FieldPatch, IndexState, IssueContext, IssueId, Numbering,
    MAX_CONTEXT_BYTES,
};
use dit_vcs::Repo;
use serde_json::Value;

use crate::{
    commit_outside_dit, draft, draft_with, force_number, issue_with, stop_a_rebase, workspace,
    write_doc,
};

fn context(dit: &Dit, reference: &str, budget: usize) -> IssueContext {
    dit.issue_context(&ContextRequest::new(reference, budget))
        .unwrap()
}

fn json(dit: &Dit, id: &IssueId, budget: usize) -> Value {
    context(dit, id.as_str(), budget).to_json().unwrap()
}

fn text(dit: &Dit, id: &IssueId, budget: usize) -> String {
    context(dit, id.as_str(), budget).to_text().unwrap()
}

fn create(dit: &mut Dit, title: &str, body: &str) -> IssueId {
    let mut tx = dit.transaction("farid").unwrap();
    let id = tx.create_issue(draft_with(title, body)).unwrap();
    tx.commit("create").unwrap();
    id
}

fn with_status(dit: &mut Dit, title: &str, status: &str) -> IssueId {
    issue_with(
        dit,
        title,
        FieldPatch {
            status: Some(status.into()),
            ..FieldPatch::default()
        },
    )
}

fn blocked_by(dit: &mut Dit, id: &IssueId, blockers: Vec<IssueId>) {
    let mut tx = dit.transaction("farid").unwrap();
    tx.set_fields(
        id,
        FieldPatch {
            blocked_by: Some(blockers),
            ..FieldPatch::default()
        },
    )
    .unwrap();
    tx.commit("block").unwrap();
}

/// One string field of every item, in order.
fn column<'a>(section: &'a Value, field: &str) -> Vec<&'a str> {
    section["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item[field].as_str().unwrap())
        .collect()
}

/// The context page (proposal Part 2, N4.6): one budgeted read per task —
/// the issue, what it waits on, the decisions that apply, the code to read —
/// and a budget that never cuts silently: whatever it drops is named in the
/// closing line.
#[test]
fn the_context_page_reads_within_a_budget_and_names_its_cuts() {
    use dit_vcs::Repo;

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    let _ = crate::workspace(path);
    std::fs::create_dir_all(path.join("service")).unwrap();
    std::fs::write(
        path.join("service/export_gate.py"),
        "def run_gate():\n    return 1\n",
    )
    .unwrap();
    std::fs::create_dir_all(path.join(".dit")).unwrap();
    std::fs::write(
        path.join(".dit/config.yaml"),
        "schema_version: 1\nlayout: root\nnumbering: local\ncode:\n  - { id: web, include: [\"service/**\"] }\n",
    )
    .unwrap();
    let repo = Repo::open(path).unwrap();
    repo.add(".").unwrap();
    repo.commit("the service").unwrap();
    let mut dit = dit_core::Dit::open(path).unwrap();
    dit.refresh_code().unwrap();

    // The task, waiting on an open question, naming a digest in its body.
    let question = {
        let mut tx = dit.transaction("farid").unwrap();
        let q = tx
            .create_issue(draft_with("Tidy the units first?", "The answer."))
            .unwrap();
        tx.commit("create").unwrap().unwrap();
        q
    };
    let task = {
        let mut tx = dit.transaction("farid").unwrap();
        let t = tx
            .create_issue(draft_with(
                "Ship the export gate",
                "Read [[docs/digests/design.md]] before touching the gate.",
            ))
            .unwrap();
        tx.set_fields(
            &t,
            dit_model::FieldPatch {
                blocked_by: Some(vec![question]),
                ..Default::default()
            },
        )
        .unwrap();
        tx.commit("create").unwrap().unwrap();
        t
    };
    let task_ref = task.short_ref().as_str().to_owned();

    // A decision that applies, linked from its own page.
    write_doc(
        &mut dit,
        "docs/decisions/gate.md",
        &format!("---\nkind: adr\ntitle: One gate per site\n---\n\nApplies to [[{task_ref}]].\n"),
    );
    write_doc(
        &mut dit,
        "docs/digests/design.md",
        "---\nkind: digest\ntitle: The gate design\n---\n\n## What it says\n",
    );

    let full = dit.ai_page("#2", 3000).unwrap();
    for expected in [
        "Ship the export gate",
        "waits on",
        "Tidy the units first?",
        "decisions that apply",
        "gate.md — One gate per site",
        "digests",
        "design.md — The gate design",
        "export_gate.py",
        "run_gate",
    ] {
        assert!(full.contains(expected), "missing `{expected}`:\n{full}");
    }
    assert!(
        !full.contains("over budget"),
        "nothing dropped at 3000:\n{full}"
    );

    // A small budget keeps the header, cuts whole sections, and says so —
    // with the command that fits them.
    let tight = dit.ai_page("#2", 40).unwrap();
    assert!(tight.contains("Ship the export gate"), "{tight}");
    assert!(
        tight.contains(&format!("ai page {} --budget 3000", task.as_str())),
        "{tight}"
    );
    assert!(!tight.contains("page #2"), "{tight}");
    assert!(!tight.contains("export_gate.py"), "{tight}");
}

#[test]
fn an_ambiguous_reference_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let first = create(&mut dit, "First", "Body.");
    let second = create(&mut dit, "Second", "Body.");
    force_number(&mut dit, &second, 1);

    let shared = dit.issue_context(&ContextRequest::new("#1", 3000));
    assert!(
        matches!(shared, Err(DitError::Ambiguous { .. })),
        "{shared:?}"
    );
    assert_eq!(context(&dit, first.as_str(), 3000).issue.id, first);
}

#[test]
fn missing_cancelled_and_unnumbered_blockers_are_named() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let cancelled = with_status(&mut dit, "Dropped upstream", "cancelled");
    let done = with_status(&mut dit, "Shipped upstream", "done");
    let missing = with_status(&mut dit, "Deleted upstream", "todo");
    let mut tx = dit.transaction("farid").unwrap();
    tx.delete_issue(&missing).unwrap();
    tx.commit("delete").unwrap();
    let issue = create(&mut dit, "Waits on four", "Body.");
    dit.set_numbering(Numbering::OnMerge).unwrap();
    let unnumbered = with_status(&mut dit, "Not numbered yet", "todo");
    blocked_by(&mut dit, &issue, vec![done, unnumbered, cancelled, missing]);

    let page = json(&dit, &issue, 3000);
    let blockers = &page["sections"]["blockers"];
    assert_eq!(blockers["total"], 4);
    assert_eq!(
        column(blockers, "state"),
        ["missing", "cancelled", "waiting", "satisfied"]
    );
    let ids: Vec<&str> = blockers["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["locator"]["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [&missing, &cancelled, &unnumbered, &done].map(|id| id.as_str())
    );
    let gone = &blockers["items"][0];
    assert_eq!(gone["reachable"], false);
    assert_eq!(gone["unreachable_reason"], "missing");
    assert_eq!(gone["title"], Value::Null);
    assert_eq!(gone["short_ref"], missing.short_ref().as_str());
    assert_eq!(blockers["items"][2]["number"], Value::Null);
    assert_eq!(page["readiness"]["state"], "blocked");

    let text = text(&dit, &issue, 3000);
    assert!(
        text.contains(&format!("{} Not numbered yet", unnumbered.short_ref())),
        "{text}"
    );
    assert!(!text.contains(" # "), "a bare # names nothing:\n{text}");
}

#[test]
fn an_unnumbered_issue_is_headed_by_its_short_ref() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    dit.set_numbering(Numbering::OnMerge).unwrap();
    let id = create(&mut dit, "Fresh", "Body.");
    let text = text(&dit, &id, 3000);
    assert!(
        text.starts_with(&format!("{} Fresh", id.short_ref())),
        "{text}"
    );
}

/// An issue with two blockers and a body of many lines.
fn long_issue(dit: &mut Dit) -> IssueId {
    let a = with_status(dit, "First blocker", "todo");
    let b = with_status(dit, "Second blocker", "todo");
    let body: String = (0..60).map(|n| format!("- step {n}\n")).collect();
    let id = create(dit, "A long story", &body);
    blocked_by(dit, &id, vec![a, b]);
    id
}

#[test]
fn a_zero_budget_returns_identity_and_omission_counts() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let id = long_issue(&mut dit);

    let page = json(&dit, &id, 0);
    assert_eq!(page["issue"]["id"], id.as_str());
    assert_eq!(page["budget"]["used"], 0);
    let blockers = &page["sections"]["blockers"];
    assert_eq!(blockers["availability"], "omitted");
    assert_eq!(blockers["omitted"]["budget"], 2);
    assert_eq!(blockers["items"], serde_json::json!([]));
    assert!(!blockers["more"].as_array().unwrap().is_empty());
    let body = &page["sections"]["body"];
    assert_eq!(body["shown"], 0);
    assert_eq!(body["text"], "");
    assert_eq!(body["omitted"]["budget"], body["total"]);
    assert_eq!(page["budget"]["next"], 3000);
    let retry = page["budget"]["retry"]["shell"].as_str().unwrap();
    assert!(retry.ends_with("--budget 3000"), "{retry}");

    let text = text(&dit, &id, 0);
    assert!(text.contains("A long story"), "{text}");
    assert!(text.contains("waits on: 2 omitted"), "{text}");
    assert!(text.contains("--budget 3000"), "{text}");
}

#[test]
fn the_default_budget_shows_everything_that_fits() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let id = long_issue(&mut dit);
    let page = json(&dit, &id, 3000);
    assert_eq!(page["sections"]["blockers"]["availability"], "complete");
    assert_eq!(page["sections"]["body"]["availability"], "complete");
    let used = page["budget"]["used"].as_u64().unwrap();
    assert!(used > 0 && used <= 3000, "{used}");
    assert_eq!(page["budget"]["next"], Value::Null);
    assert_eq!(page["budget"]["retry"], Value::Null);
}

#[test]
fn an_empty_section_is_complete_not_omitted() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let id = create(&mut dit, "Free to start", "Body.");
    let page = json(&dit, &id, 0);
    let blockers = &page["sections"]["blockers"];
    assert_eq!(blockers["availability"], "complete");
    assert_eq!(blockers["total"], 0);
    assert_eq!(page["sections"]["body"]["availability"], "omitted");
}

#[test]
fn a_unicode_body_is_cut_on_a_line() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let body: String = (0..400)
        .map(|n| format!("- Pengguna kehilangan draf {n}, 下書きを復元 🧾 \"faktur\"\n"))
        .collect();
    let id = create(&mut dit, "Pulihkan draf faktur 下書き", &body);
    let stored = dit.get(id.as_str()).unwrap().unwrap().issue.body;

    let page = json(&dit, &id, 200);
    let shown = page["sections"]["body"]["text"].as_str().unwrap();
    assert!(!shown.is_empty());
    let rest = stored.strip_prefix(shown).expect("a prefix of the body");
    assert!(rest.starts_with('\n'), "cut inside a line");
    assert!(page["budget"]["used"].as_u64().unwrap() <= 200);
    let back: Value = serde_json::from_str(&page.to_string()).unwrap();
    assert_eq!(back, page);
}

#[test]
fn every_body_line_costs_at_least_one_token() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let id = create(&mut dit, "Short lines", &"a\n".repeat(300));
    let page = json(&dit, &id, 100);
    assert_eq!(page["sections"]["body"]["shown"], 100);
    assert_eq!(page["budget"]["used"], 100);
}

#[test]
fn the_budget_has_a_range() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let id = create(&mut dit, "Any", "Body.");
    let over = dit.issue_context(&ContextRequest::new(id.as_str(), 20_001));
    assert!(matches!(over, Err(DitError::Refuse(_))), "{over:?}");
    assert!(dit.ai_page(id.as_str(), usize::MAX).is_ok());
}

/// Everything a hostile workspace can stretch at once: control characters
/// (six bytes each in JSON) and quotes, in every authored field the answer
/// always carries, and more content than any budget shows.
#[test]
fn no_answer_exceeds_the_byte_cap() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let mut tx = dit.transaction("farid").unwrap();
    let blockers: Vec<IssueId> = (0..60)
        .map(|n| {
            tx.create_issue(draft(&format!("{n} {}", "\"".repeat(400))))
                .unwrap()
        })
        .collect();
    let mut wide = draft_with("\"", &"\"\u{1}\"\u{1}\"\u{1}\"\u{1}\n".repeat(33_000));
    wide.title = "\"".repeat(5_000);
    wide.assignees = (0..200)
        .map(|n| format!("{n}{}", "\"".repeat(500)))
        .collect();
    wide.blocked_by = blockers;
    let id = tx.create_issue(wide).unwrap();
    tx.commit("wide").unwrap();

    let page = context(&dit, id.as_str(), 20_000);
    let text = page.to_text().unwrap();
    let json = page.to_json().unwrap();
    assert!(text.len() <= MAX_CONTEXT_BYTES, "{}", text.len());
    assert!(json.to_string().len() <= MAX_CONTEXT_BYTES);
    assert_eq!(json["sections"]["blockers"]["omitted"]["limit"], 10);
    assert_eq!(json["issue"]["title_truncated"], true);
    assert_eq!(json["issue"]["assignees_omitted"], 184);
}

#[test]
fn the_same_revision_renders_the_same_bytes() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let id = long_issue(&mut dit);
    let request = ContextRequest::new(id.as_str(), 3000);
    let render = |dit: &Dit| {
        let page = dit.issue_context(&request).unwrap();
        (page.to_json().unwrap().to_string(), page.to_text().unwrap())
    };
    let first = render(&dit);
    assert_eq!(render(&dit), first);
    assert_eq!(render(&Dit::open(tmp.path()).unwrap()), first);
}

#[test]
fn the_page_names_its_revision() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let id = create(&mut dit, "Any", "Body.");
    let head = Repo::open(tmp.path()).unwrap().head().unwrap();
    let page = json(&dit, &id, 3000);
    assert_eq!(page["schema"], "dit.issue-context");
    assert_eq!(page["version"], 1);
    assert_eq!(page["index"]["state"], "current");
    assert_eq!(page["index"]["revision"], head);
    assert_eq!(page["index"]["head"], head);
}

#[test]
fn a_settled_read_fails_while_a_rebase_is_stopped() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let id = create(&mut dit, "Any", "Body.");
    stop_a_rebase(tmp.path());

    let request = ContextRequest::new(id.as_str(), 3000);
    let settled = dit.issue_context_current(&request);
    assert!(
        matches!(settled, Err(DitError::NotCurrent { .. })),
        "{settled:?}"
    );
    let page = dit.issue_context(&request).unwrap();
    assert_eq!(page.index.state, IndexState::Rebasing);
    let text = page.to_text().unwrap();
    assert!(text.contains("index: rebasing"), "{text}");
}

#[test]
fn a_settled_read_catches_up_first() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let id = create(&mut dit, "Any", "Body.");
    commit_outside_dit(tmp.path(), "notes.txt", Some("someone else's work\n"));

    let request = ContextRequest::new(id.as_str(), 3000);
    let stale = dit.issue_context(&request).unwrap();
    assert_eq!(stale.index.state, IndexState::Behind);
    let settled = dit.issue_context_current(&request).unwrap();
    assert_eq!(settled.index.state, IndexState::Current);
    assert_eq!(settled.index.revision, settled.index.head);
}

#[test]
fn a_permalink_survives_a_renumber() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    create(&mut dit, "Older", "Body.");
    let younger = create(&mut dit, "Younger", "Body.");
    force_number(&mut dit, &younger, 1);
    let mut request = ContextRequest::new(younger.as_str(), 0);
    request.workspace = Some("acme".into());
    request.base_url = Some("https://dit.example.com/".into());
    let before = dit.issue_context(&request).unwrap().to_json().unwrap();
    let path = format!("/w/acme/#/issue/{}", younger.as_str());
    assert_eq!(before["issue"]["permalink"]["path"], path);
    assert_eq!(
        before["issue"]["permalink"]["url"],
        format!("https://dit.example.com{path}")
    );

    dit.renumber_duplicates().unwrap();
    let after = dit.issue_context(&request).unwrap().to_json().unwrap();
    assert_eq!(after["issue"]["id"], before["issue"]["id"]);
    assert_eq!(after["issue"]["permalink"], before["issue"]["permalink"]);
    assert_ne!(after["issue"]["number"], before["issue"]["number"]);
}

/// A listing stops at 500 issues; a reference and a dependency must not. The
/// files arrive the way a pull brings them, in one commit, so the index reads
/// them in one batch.
#[test]
fn an_issue_past_five_hundred_is_reachable() {
    let tmp = tempfile::tempdir().unwrap();
    drop(workspace(tmp.path()));
    let id_of = |n: u32| IssueId::parse(&format!("01K3M5QQQQ{n:07}000000000")).unwrap();
    let last = id_of(501);
    for n in 1..=501 {
        let folder = tmp.path().join(format!("issues/2026/01/issue-{n}"));
        std::fs::create_dir_all(&folder).unwrap();
        let blocked_by = if n == 1 { last.as_str() } else { "" };
        std::fs::write(
            folder.join("README.md"),
            format!(
                "---\nid: {}\nnumber: {n}\ntitle: Issue {n}\ntype: task\nstatus: todo\n\
                 blocked_by: [{blocked_by}]\ncreated: 2026-01-01T00:00:00Z\n\
                 updated: 2026-01-01T00:00:00Z\n---\n",
                id_of(n).as_str()
            ),
        )
        .unwrap();
    }
    commit_outside_dit(tmp.path(), "issues", None);
    let dit = Dit::open(tmp.path()).unwrap();

    let found = dit.query("number = 501", None).unwrap();
    assert_eq!(found[0].issue.id, last);
    assert_eq!(context(&dit, last.as_str(), 3000).issue.number, Some(501));
    let page = json(&dit, &id_of(1), 3000);
    assert_eq!(page["sections"]["blockers"]["items"][0]["number"], 501);
}

fn comment(dit: &mut Dit, id: &IssueId, author: &str, reply_to: Option<IssueId>, body: &str) {
    let mut tx = dit.transaction(author).unwrap();
    tx.comment(id, author, reply_to.as_ref(), body).unwrap();
    tx.commit("comment").unwrap();
}

#[test]
fn a_follow_up_comment_is_navigable() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let id = create(&mut dit, "Drafts", "Body.");
    let mut tx = dit.transaction("pm-1").unwrap();
    for n in 1..=6 {
        tx.comment(&id, "pm-1", None, &format!("Remark {n}."))
            .unwrap();
    }
    let latest = "\nChanged requirement: seven days.\n\nThe reasons are long.";
    tx.comment(&id, "pm-1", None, latest).unwrap();
    tx.commit("comments").unwrap();
    let newest = dit.comments(&id).unwrap().pop().unwrap();

    let page = json(&dit, &id, 3000);
    let comments = &page["sections"]["comments"];
    assert_eq!(comments["total"], 7);
    assert_eq!(comments["shown"], 5);
    assert_eq!(comments["omitted"]["limit"], 2);
    assert_eq!(comments["order"], "newest_first");
    let first = &comments["items"][0];
    assert_eq!(first["locator"]["kind"], "comment");
    assert_eq!(first["locator"]["id"], newest.id.as_str());
    assert_eq!(first["locator"]["issue"], id.as_str());
    let argv = comments["more"][0]["argv"].as_array().unwrap();
    assert_eq!(argv[1..], ["issue", "show", id.as_str()]);
    let changed = "Changed requirement: seven days.";
    assert!(
        comments["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["excerpt"] == changed && c["excerpt_truncated"] == false),
        "{comments}"
    );
    assert!(text(&dit, &id, 3000).contains(changed));
}

#[test]
fn comments_stay_navigable_without_excerpts() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let id = create(&mut dit, "Drafts", "Body.");
    comment(&mut dit, &id, "farid", None, &"long ".repeat(200));

    let none = json(&dit, &id, 0);
    let comments = &none["sections"]["comments"];
    assert_eq!(comments["shown"], 0);
    assert_eq!(comments["total"], 1);
    assert!(!comments["more"].as_array().unwrap().is_empty());

    let whole = json(&dit, &id, 3000);
    let whole = &whole["sections"]["comments"]["items"][0];
    assert_eq!(whole["excerpt"].as_str().unwrap().chars().count(), 160);
    assert_eq!(whole["excerpt_truncated"], true);

    // Room for who and when, not for what: the budget said so, and a larger
    // one is suggested.
    let tight = json(&dit, &id, 80);
    let comments = &tight["sections"]["comments"];
    assert_eq!(comments["shown"], 1);
    assert_eq!(comments["items"][0]["excerpt"], Value::Null);
    assert_eq!(tight["budget"]["next"], 3000);
}

#[test]
fn an_unanswered_thread_is_an_open_question() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    // The issue's voice is its assignee, farid.
    let id = create(&mut dit, "Drafts", "Body.");
    comment(&mut dit, &id, "pm-1", None, "Seven days, or on submit?");
    let asked = dit.comments(&id).unwrap()[0].id;

    let page = json(&dit, &id, 3000);
    let questions = &page["sections"]["questions"];
    assert_eq!(questions["total"], 1);
    assert_eq!(questions["items"][0]["locator"]["id"], asked.as_str());
    assert_eq!(questions["items"][0]["author"], "pm-1");
    assert_eq!(questions["items"][0]["replies"], 0);
    assert!(text(&dit, &id, 3000).contains("open questions"));

    comment(&mut dit, &id, "farid", Some(asked), "Seven days.");
    let page = json(&dit, &id, 3000);
    assert_eq!(page["sections"]["questions"]["total"], 0);
}
