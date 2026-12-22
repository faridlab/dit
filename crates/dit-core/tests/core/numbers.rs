//! `#numbers`: allocating one that is free.

use std::path::Path;

use dit_core::Dit;
use dit_model::IssueId;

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
