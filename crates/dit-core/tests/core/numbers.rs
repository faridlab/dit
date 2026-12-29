//! `#numbers`: allocating one that is free, and repairing shared ones.

use std::path::Path;

use dit_core::Dit;
use dit_model::{FieldPatch, IssueId, Numbering};

use crate::{draft_with, workspace};

fn git(path: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(path)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn create(dit: &mut Dit, title: &str, body: &str) -> IssueId {
    let mut tx = dit.transaction("farid").unwrap();
    let id = tx.create_issue(draft_with(title, body)).unwrap();
    tx.commit("create").unwrap();
    id
}

fn number(dit: &Dit, id: &IssueId) -> Option<u32> {
    dit.get(id.as_str()).unwrap().unwrap().issue.number
}

fn force_number(dit: &mut Dit, id: &IssueId, n: u32) {
    let mut tx = dit.transaction("farid").unwrap();
    tx.set_fields(
        id,
        FieldPatch {
            number: Some(n),
            ..FieldPatch::default()
        },
    )
    .unwrap();
    tx.commit("force a number").unwrap();
}

/// Change the one issue file that holds `#from` to `#to` and commit it with
/// git alone, as a pull or another tool would: an open `Dit` has not seen it.
fn renumber_outside_dit(path: &Path, from: u32, to: u32) {
    let line = format!("number: {from}");
    let pattern = format!("^{line}$");
    let file = git(path, &["grep", "-l", "-e", &pattern, "--", "issues"]);
    let file = path.join(file);
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace(&line, &format!("number: {to}"))).unwrap();
    git(path, &["commit", "-am", "outside dit"]);
}

#[test]
fn a_stale_index_cannot_hand_out_a_used_number() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let first = create(&mut dit, "First", "Body.");
    renumber_outside_dit(tmp.path(), 1, 40);

    let next = create(&mut dit, "Next", "Body.");
    assert_eq!(number(&dit, &next), Some(41));

    // The write did not mark the stale index current: the outside change is
    // still picked up.
    dit.catch_up().unwrap();
    assert_eq!(number(&dit, &first), Some(40));
}

#[test]
fn a_file_that_no_longer_parses_still_owns_its_number() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    create(&mut dit, "First", "Body.");
    let broken = tmp.path().join("issues/2026/01/broken");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::write(
        broken.join("README.md"),
        "---\n<<<<<<< ours\nnumber: 12\n=======\nnumber: 9\n>>>>>>> theirs\n---\n",
    )
    .unwrap();

    let next = create(&mut dit, "Next", "Body.");
    assert_eq!(number(&dit, &next), Some(13));
}

#[test]
fn renumbering_duplicates_keeps_the_oldest_and_reports_text() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let oldest = create(&mut dit, "Oldest", "Body.");
    let middle = create(&mut dit, "Middle", "Follows #1 and page#1.");
    let newest = create(&mut dit, "Newest", "Body.");
    force_number(&mut dit, &middle, 1);
    force_number(&mut dit, &newest, 1);
    let other = create(&mut dit, "Other", "Body.");
    assert_eq!(number(&dit, &other), Some(2));
    let head = git(tmp.path(), &["rev-parse", "HEAD"]);

    let plan = dit.plan_duplicate_renumber().unwrap();
    let moves: Vec<(IssueId, u32, u32, IssueId)> = plan
        .moves
        .iter()
        .map(|m| (m.id, m.from, m.to, m.keeper))
        .collect();
    assert_eq!(moves, vec![(middle, 1, 3, oldest), (newest, 1, 4, oldest)]);
    assert_eq!(plan.mentions.len(), 1, "{:?}", plan.mentions);
    assert_eq!(plan.mentions[0].numbers, vec![1]);
    assert_eq!(plan.mentions[0].text, "Follows #1 and page#1.");
    assert_eq!(git(tmp.path(), &["rev-parse", "HEAD"]), head);
    assert!(!dit.status().dirty, "a dry run writes nothing");

    dit.renumber_duplicates().unwrap();
    assert_eq!(number(&dit, &oldest), Some(1));
    assert_eq!(number(&dit, &middle), Some(3));
    assert_eq!(number(&dit, &newest), Some(4));
    assert_eq!(number(&dit, &other), Some(2));
    assert_eq!(
        dit.get(middle.short_ref().as_str())
            .unwrap()
            .unwrap()
            .issue
            .id,
        middle,
        "the short ref is unchanged"
    );
    assert_eq!(
        git(
            tmp.path(),
            &["rev-list", "--count", &format!("{head}..HEAD")]
        ),
        "1",
        "one commit"
    );
    let was = dit.history(&middle, Some("number")).unwrap().pop().unwrap();
    assert_eq!(
        (was.old_value.as_deref(), was.new_value.as_deref()),
        (Some("1"), Some("3")),
        "the issue's history keeps its old number"
    );
    let message = git(tmp.path(), &["log", "-1", "--format=%B"]);
    assert!(
        message.contains(&format!("#1 -> #3 {}", middle.short_ref().as_str())),
        "{message}"
    );
    assert!(dit
        .get(middle.as_str())
        .unwrap()
        .unwrap()
        .issue
        .body
        .contains("Follows #1"));
    assert!(dit.renumber_duplicates().unwrap().moves.is_empty());
}

#[test]
fn renumbering_duplicates_refuses_on_merge_numbering_and_a_dirty_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    std::fs::write(tmp.path().join("scratch.txt"), "uncommitted").unwrap();
    assert!(
        dit.plan_duplicate_renumber().is_ok(),
        "a dry run only reads"
    );
    let err = dit.renumber_duplicates().unwrap_err();
    assert!(err.to_string().contains("not clean"), "{err}");

    dit.set_numbering(Numbering::OnMerge, "").unwrap();
    let err = dit.plan_duplicate_renumber().unwrap_err();
    assert!(err.to_string().contains("on-merge"), "{err}");
}
