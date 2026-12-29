//! The AI context of an issue: written, read back, kept by every other write,
//! and never a reason an issue is or is not ready.

use std::path::Path;

use dit_core::{
    AiContextDraft, AiContextRead, ClaimOptions, Dit, FieldPatch, IssueId, ReadyRequest,
    ReindexMode,
};

use crate::{commit_outside_dit, file_holding, issue_with, numbered_id, workspace, write_issues};

fn brief() -> AiContextDraft {
    AiContextDraft {
        summary: "Draf faktur dipulihkan saat editor dibuka kembali.".into(),
        acceptance: vec!["Batas waktu: tujuh hari.".into(), "下書きが戻る".into()],
        out_of_scope: vec!["Faktur yang sudah dikirim".into()],
        docs: vec!["docs/decisions/retensi".into()],
        code: vec!["billing:src/drafts/**".into()],
    }
}

/// As stored: a page is always named with its extension.
fn stored() -> AiContextDraft {
    AiContextDraft {
        docs: vec!["docs/decisions/retensi.md".into()],
        ..brief()
    }
}

fn set(dit: &mut Dit, id: &IssueId, draft: AiContextDraft) -> Option<String> {
    let mut tx = dit.transaction("farid").unwrap();
    tx.set_ai_context(id, draft).unwrap();
    tx.commit("ai context").unwrap()
}

fn present(dit: &Dit, id: &IssueId) -> AiContextDraft {
    match dit.ai_context(id).unwrap() {
        AiContextRead::Present { context, .. } => context.to_draft(),
        other => panic!("not present: {other:?}"),
    }
}

fn entry(dit: &Dit, id: &IssueId) -> Option<String> {
    dit.get(id.as_str()).unwrap().unwrap().issue.ai_context
}

#[test]
fn a_set_ai_context_is_in_the_file_the_index_and_a_rebuilt_index() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let id = issue_with(&mut dit, "Restore drafts", FieldPatch::default());
    assert_eq!(dit.ai_context(&id).unwrap(), AiContextRead::Absent);

    assert!(set(&mut dit, &id, brief()).is_some());
    assert_eq!(present(&dit, &id), stored());
    let kept = entry(&dit, &id);
    dit.reindex(ReindexMode::All).unwrap();
    assert_eq!(entry(&dit, &id), kept);

    assert_eq!(set(&mut dit, &id, brief()), None, "nothing to commit");
}

#[test]
fn every_other_write_keeps_the_ai_context_and_clearing_keeps_the_rest() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let id = issue_with(&mut dit, "Restore drafts", FieldPatch::default());
    set(&mut dit, &id, brief());
    let kept = entry(&dit, &id);

    let mut tx = dit.transaction("farid").unwrap();
    tx.set_body(&id, "A new description.").unwrap();
    tx.set_fields(
        &id,
        FieldPatch {
            status: Some("in_progress".into()),
            ..FieldPatch::default()
        },
    )
    .unwrap();
    tx.commit("edit").unwrap().unwrap();
    dit.claim(&id, "farid", ClaimOptions::default()).unwrap();
    assert_eq!(entry(&dit, &id), kept);

    let mut tx = dit.transaction("farid").unwrap();
    assert!(tx.clear_ai_context(&id).unwrap());
    tx.commit("clear").unwrap().unwrap();
    let after = dit.get(id.as_str()).unwrap().unwrap().issue;
    assert_eq!(after.ai_context, None);
    assert_eq!(after.body.trim(), "A new description.");
    assert_eq!(after.claimed_by.as_deref(), Some("farid"));

    let mut tx = dit.transaction("farid").unwrap();
    assert!(!tx.clear_ai_context(&id).unwrap());
    assert_eq!(tx.commit("clear again").unwrap(), None);
}

#[test]
fn a_draft_that_breaks_a_rule_is_refused_naming_every_problem() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let id = issue_with(&mut dit, "Restore drafts", FieldPatch::default());
    let refusal = |dit: &mut Dit, draft| {
        let mut tx = dit.transaction("farid").unwrap();
        tx.set_ai_context(&id, draft).unwrap_err().to_string()
    };
    let bad = AiContextDraft {
        summary: String::new(),
        acceptance: vec!["ok".into(), "a\u{1b}[2J".into()],
        docs: vec!["https://example.com/x.md".into()],
        ..brief()
    };
    let said = refusal(&mut dit, bad);
    for part in [
        "not saved",
        "summary: ",
        "acceptance item 2: ",
        "docs item 1: ",
    ] {
        assert!(said.contains(part), "{part}: {said}");
    }
    assert!(!said.contains('\u{1b}'), "{said:?}");

    // The title is on every page already.
    let same = AiContextDraft {
        summary: "restore DRAFTS".into(),
        ..brief()
    };
    assert!(refusal(&mut dit, same).contains("repeats the title"));
    assert_eq!(dit.ai_context(&id).unwrap(), AiContextRead::Absent);
}

#[test]
fn a_block_written_by_hand_is_read_and_one_of_another_version_is_not_replaced() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let id = issue_with(&mut dit, "Restore drafts", FieldPatch::default());
    let file = file_holding(tmp.path(), "title: Restore drafts");
    let text = std::fs::read_to_string(tmp.path().join(&file)).unwrap();
    let with = |block: &str| text.replace("\nstatus:", &format!("\n{block}\nstatus:"));

    let block = "ai_context:\n  version: 1\n  summary: By hand";
    commit_outside_dit(tmp.path(), &file, Some(&with(block)));
    dit.catch_up().unwrap();
    assert_eq!(present(&dit, &id).summary, "By hand");

    let block = "ai_context:\n  version: 2\n  goal: By a later DIT";
    commit_outside_dit(tmp.path(), &file, Some(&with(block)));
    dit.catch_up().unwrap();
    let mut tx = dit.transaction("farid").unwrap();
    let set = tx.set_ai_context(&id, brief()).map(drop);
    for refused in [set, tx.clear_ai_context(&id).map(drop)] {
        let said = refused.unwrap_err().to_string();
        assert!(said.contains("version 2"), "{said}");
    }
    drop(tx);
    assert_eq!(
        std::fs::read_to_string(tmp.path().join(&file)).unwrap(),
        with(block)
    );
}

/// What decides who may pick what, for a set of issues that differ in
/// blockers, lane, status and proof: the lists, and each claim's answer.
fn readiness_answers(path: &Path, block: impl Fn(u32) -> String) -> String {
    drop(workspace(path));
    let mut workflow = dit_model::Workflow::default_workflow();
    workflow.coordination.readiness.proof = dit_model::ProofMode::Required;
    std::fs::create_dir_all(path.join(".dit")).unwrap();
    let workflow = dit_parse::write_workflow(&workflow);
    commit_outside_dit(path, ".dit/workflow.yaml", Some(&workflow));
    write_issues(path, 8, |n| {
        let fields = match n {
            2 => "lane: backend\n".to_owned(),
            3 => format!("blocked_by: [{}]\n", numbered_id(1).as_str()),
            4 => "needs_scenarios: [register]\n".to_owned(),
            5 => format!("blocked_by: [{}]\n", numbered_id(99).as_str()),
            _ => String::new(),
        };
        format!("{fields}{}", block(n))
    });
    let mut dit = Dit::open(path).unwrap();
    dit.catch_up().unwrap();
    let mut out = String::new();
    for lane in [None, Some("backend")] {
        for until in [None, Some("review")] {
            let list = dit
                .ready_list(&ReadyRequest {
                    lane: lane.map(str::to_owned),
                    until: until.map(str::to_owned),
                    ..ReadyRequest::new("ani")
                })
                .unwrap()
                .to_json();
            out.push_str(&format!("{}\n{}\n", list["ready"], list["held"]));
            for list in [dit.ready(lane, until), dit.unproven(lane, until)] {
                for row in list.unwrap() {
                    out.push_str(&format!(
                        "{:?} {:?}\n",
                        row.issue.issue.number, row.readiness
                    ));
                }
            }
        }
    }
    for n in 1..=8 {
        let claim = dit.claim(&numbered_id(n), "ani", ClaimOptions::default());
        out.push_str(&format!("{n} {claim:?}\n"));
    }
    out
}

#[test]
fn an_ai_context_changes_no_readiness() {
    let (without, with) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let plain = readiness_answers(without.path(), |_| String::new());
    let briefed = readiness_answers(with.path(), |n| {
        match n % 4 {
            0 => "ai_context:\n  version: 1\n  summary: Blocked until paid\n  docs:\n    - docs/x.md\n",
            1 => "ai_context: nonsense\n",
            2 => "ai_context:\n  version: 7\n  ready: no\n",
            _ => "ai_context:\n  version: 1\n",
        }
        .to_owned()
    });
    assert!(plain.contains("Refuse"), "the set holds a refused claim");
    assert_eq!(plain, briefed);
}

#[test]
fn a_lane_s_open_issues_are_listed_with_what_their_ai_context_holds() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    drop(workspace(path));
    for (file, text) in [
        (
            ".dit/config.yaml",
            "schema_version: 1\nlayout: root\nnumbering: local\ncode:\n  \
             - { id: web, include: [\"src/**\"] }\n",
        ),
        ("docs/here.md", "Text.\n"),
    ] {
        std::fs::create_dir_all(path.join(file).parent().unwrap()).unwrap();
        commit_outside_dit(path, file, Some(text));
    }
    write_issues(path, 7, |n| match n {
        1 => "lane: backend\nai_context:\n  version: 1\n  summary: Done\n  docs:\n    \
              - docs/here.md\n    - docs/gone.md\n  code:\n    - web:src/**\n    - x:y\n"
            .to_owned(),
        2 => "lane: backend\n".to_owned(),
        3 => "lane: backend\nai_context: nonsense\n".to_owned(),
        // Another lane, no lane, finished, given up.
        4 => "lane: frontend\n".to_owned(),
        _ => String::new(),
    });
    for (n, status) in [(6, "done"), (7, "cancelled")] {
        let file = file_holding(path, &format!("title: Issue {n}"));
        let text = std::fs::read_to_string(path.join(&file)).unwrap();
        let text = text.replace(
            "status: todo\n",
            &format!("status: {status}\nlane: backend\n"),
        );
        commit_outside_dit(path, &file, Some(&text));
    }
    let mut dit = Dit::open(path).unwrap();
    dit.catch_up().unwrap();
    let ready = |dit: &Dit| format!("{:?}", dit.ready(Some("backend"), None).unwrap());
    let before = ready(&dit);

    let report = dit.ai_context_check("backend").unwrap();
    let states: Vec<(Option<u32>, &str)> = report
        .issues
        .iter()
        .map(|i| (i.number, i.read.state()))
        .collect();
    assert_eq!(
        states,
        [
            (Some(1), "present"),
            (Some(2), "absent"),
            (Some(3), "invalid")
        ]
    );
    let gone: Vec<String> = report.issues[0]
        .unreachable
        .iter()
        .map(dit_core::Pointer::text)
        .collect();
    assert_eq!(
        gone,
        [
            "docs/gone.md (missing)",
            "web:src/** (not_indexed)",
            "x:y (not_registered)"
        ]
    );
    assert_eq!(report.unreadable_issues, 0);
    assert_eq!(ready(&dit), before, "a report gates nothing");
    assert!(dit.ai_context_check("ghost").unwrap().issues.is_empty());

    // An issue nobody can read may be in any lane.
    let file = file_holding(path, "title: Issue 5");
    commit_outside_dit(path, &file, Some(crate::BROKEN));
    dit.catch_up().unwrap();
    let report = dit.ai_context_check("backend").unwrap();
    assert_eq!(report.unreadable_issues, 1);
}
