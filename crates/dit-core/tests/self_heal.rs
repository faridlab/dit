//! The index heals itself from whatever git says, without `dit reindex`.
//!
//! Found in use: an AI agent changed an issue and committed with git
//! directly. The issue's fields caught up on the next open, but its history
//! did not — the change was missing from the activity feed, and `dit doctor`
//! said "index is behind — run `dit reindex`".

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::Command;

use dit_core::{DiagnosticLevel, Dit, ReindexMode};
use dit_model::{FieldPatch, IssueDraft, IssueKind};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A workspace with one issue, made through DIT; answers its file.
fn workspace_with_an_issue(dir: &Path) -> String {
    Dit::init(dir, &std::env::current_exe().unwrap()).unwrap();
    let mut dit = Dit::open(dir).unwrap();
    let mut tx = dit.transaction("farid").unwrap();
    tx.create_issue(IssueDraft {
        title: "Login fails".into(),
        kind: IssueKind::Task,
        status: Some("todo".into()),
        priority: None,
        reporter: None,
        assignees: vec![],
        labels: vec![],
        epic: None,
        estimate: None,
        sprint: None,
        due: None,
        start: None,
        blocked_by: vec![],
        fed_by: vec![],
        lane: None,
        flows: Vec::new(),
        number: None,
        body: String::new(),
    })
    .unwrap();
    tx.commit("create").unwrap();
    git(dir, &["ls-files", "issues"])
        .lines()
        .find(|l| l.ends_with("README.md"))
        .unwrap()
        .to_owned()
}

/// Change a field the way an agent with a text editor and git would.
fn edit_outside_dit(dir: &Path, file: &str, from: &str, to: &str, message: &str) {
    let path = dir.join(file);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains(from), "{text}");
    std::fs::write(&path, text.replace(from, to)).unwrap();
    git(dir, &["commit", "-q", "-am", message]);
}

fn index_is_current(dit: &Dit) -> bool {
    dit.doctor()
        .iter()
        .any(|d| d.code == "index" && d.level == DiagnosticLevel::Ok)
}

#[test]
fn a_commit_made_outside_dit_reaches_the_history_on_the_next_open() {
    let tmp = tempfile::tempdir().unwrap();
    let file = workspace_with_an_issue(tmp.path());
    edit_outside_dit(
        tmp.path(),
        &file,
        "status: todo",
        "status: in_progress",
        "agent: start",
    );

    let dit = Dit::open(tmp.path()).unwrap();
    let id = dit.resolve("#1").unwrap();
    let statuses: Vec<Option<String>> = dit
        .history(&id, Some("status"))
        .unwrap()
        .into_iter()
        .map(|e| e.new_value)
        .collect();
    assert_eq!(
        statuses,
        [Some("todo".to_owned()), Some("in_progress".to_owned())]
    );
    assert!(index_is_current(&dit), "{:?}", dit.doctor());
}

#[test]
fn a_rewritten_history_is_rebuilt_not_extended() {
    let tmp = tempfile::tempdir().unwrap();
    let file = workspace_with_an_issue(tmp.path());
    edit_outside_dit(
        tmp.path(),
        &file,
        "status: todo",
        "status: in_progress",
        "agent: start",
    );
    drop(Dit::open(tmp.path()).unwrap());

    // The agent amends: the commit the index stopped at is gone from HEAD.
    let text = std::fs::read_to_string(tmp.path().join(&file)).unwrap();
    std::fs::write(
        tmp.path().join(&file),
        text.replace("status: in_progress", "status: done"),
    )
    .unwrap();
    git(
        tmp.path(),
        &["commit", "-q", "-a", "--amend", "-m", "agent: finish"],
    );

    let dit = Dit::open(tmp.path()).unwrap();
    let id = dit.resolve("#1").unwrap();
    let statuses: Vec<Option<String>> = dit
        .history(&id, Some("status"))
        .unwrap()
        .into_iter()
        .map(|e| e.new_value)
        .collect();
    assert_eq!(
        statuses,
        [Some("todo".to_owned()), Some("done".to_owned())],
        "the rewritten-away step is not in the history"
    );
    assert!(index_is_current(&dit), "{:?}", dit.doctor());
}

/// What healing cannot fix, it names: an issue file an agent broke cannot
/// be read, so its issue drops out of every list — and that must be visible
/// without running `dit doctor`. Fixed and committed, it is read again.
#[test]
fn a_file_that_cannot_be_read_is_named_until_it_is_fixed() {
    let tmp = tempfile::tempdir().unwrap();
    let file = workspace_with_an_issue(tmp.path());
    let good = std::fs::read_to_string(tmp.path().join(&file)).unwrap();
    std::fs::write(tmp.path().join(&file), "---\ntitle: [unclosed\n").unwrap();
    git(tmp.path(), &["commit", "-q", "-am", "agent: broke it"]);

    let dit = Dit::open(tmp.path()).unwrap();
    let unreadable = dit.unreadable_files().unwrap();
    assert_eq!(unreadable.len(), 1, "{unreadable:?}");
    assert_eq!(unreadable[0].path, file);
    assert!(!unreadable[0].reason.is_empty());
    drop(dit);

    std::fs::write(tmp.path().join(&file), good).unwrap();
    git(tmp.path(), &["commit", "-q", "-am", "fixed"]);
    let dit = Dit::open(tmp.path()).unwrap();
    assert!(dit.unreadable_files().unwrap().is_empty());
    assert!(dit.resolve("#1").is_ok());
}

/// Git quotes a non-ASCII path unless asked for NUL-separated output; a
/// quoted path names no file, so the issue dropped out of the index.
#[test]
fn an_issue_in_a_non_ascii_folder_stays_indexed() {
    let tmp = tempfile::tempdir().unwrap();
    let file = workspace_with_an_issue(tmp.path());
    // Set here so a developer's own `core.quotepath=false` cannot hide it.
    git(tmp.path(), &["config", "core.quotepath", "true"]);
    let folder = file.strip_suffix("/README.md").unwrap();
    // The id prefix stays, as a slug written from a non-Latin title would.
    let renamed = format!("{folder}-é-日本");
    git(tmp.path(), &["mv", folder, &renamed]);
    git(tmp.path(), &["commit", "-q", "-m", "rename by hand"]);

    let mut dit = Dit::open(tmp.path()).unwrap();
    let id = dit.resolve("#1").unwrap();

    // A rebuild from nothing reads it.
    dit.reindex(ReindexMode::All).unwrap();
    assert!(
        dit.get(id.as_str()).unwrap().is_some(),
        "gone after rebuild"
    );

    // So does the re-read after DIT's own commit, history included.
    let mut tx = dit.transaction("farid").unwrap();
    tx.set_fields(
        &id,
        FieldPatch {
            status: Some("done".into()),
            ..FieldPatch::default()
        },
    )
    .unwrap();
    tx.commit("finish").unwrap();
    assert_eq!(dit.get(id.as_str()).unwrap().unwrap().issue.status, "done");
    let last = dit.history(&id, Some("status")).unwrap().pop().unwrap();
    assert_eq!(last.new_value.as_deref(), Some("done"));
}
