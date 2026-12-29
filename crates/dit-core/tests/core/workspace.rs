//! Opening a workspace and the write pipeline: the lock, abort, rollback, the watcher, the alias.

use dit_core::{spawn_watcher, Dit, DitError};
use dit_vcs::Repo;

use crate::{draft, issue_with, workspace};

#[test]
fn open_rejects_a_plain_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let err = Dit::open(tmp.path()).unwrap_err();
    assert!(
        err.to_string().contains("not inside a git repository"),
        "{err}"
    );
}

#[test]
fn abort_discards_everything_and_makes_no_commit() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let head_before = dit.status().head;

    let mut tx = dit.transaction("farid").unwrap();
    tx.create_issue(draft("Login timeout")).unwrap();
    tx.abort();

    assert_eq!(dit.status().head, head_before, "no commit happened");
    assert!(
        dit.query("", None).unwrap().is_empty(),
        "nothing was indexed"
    );
    assert!(!dit.status().dirty, "no stray files on disk");
    // The lock is gone, so the next writer can proceed.
    let mut tx = dit.transaction("farid").unwrap();
    tx.create_issue(draft("Fresh start")).unwrap();
    tx.commit("works after abort").unwrap().unwrap();
}

#[test]
fn a_second_writer_is_told_who_holds_the_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let mut other = Dit::open(tmp.path()).unwrap();

    let _tx = dit.transaction("farid").unwrap();
    let err = other.transaction("budi").unwrap_err();
    match err {
        DitError::Busy { held_by } => assert_eq!(held_by, "farid"),
        other => panic!("expected Busy, got {other:?}"),
    }
}

#[test]
fn a_failed_git_commit_rolls_the_files_back() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let mut tx = dit.transaction("farid").unwrap();
    tx.create_issue(draft("Login timeout")).unwrap();
    // A stale git index lock makes `git add` fail after the files are already
    // on disk — a real post-write failure, not a simulated one.
    std::fs::write(tmp.path().join(".git/index.lock"), b"stale").unwrap();
    let err = tx.commit("create").unwrap_err();
    assert!(err.to_string().contains("git"), "{err}");
    std::fs::remove_file(tmp.path().join(".git/index.lock")).unwrap();
    assert!(!dit.status().dirty, "the written file was rolled back");
    assert!(dit.query("", None).unwrap().is_empty());
}

#[test]
fn the_alias_is_persisted_per_clone_and_validated() {
    let tmp = tempfile::tempdir().unwrap();
    let dit = workspace(tmp.path());
    assert_eq!(dit.me(), None, "nothing configured yet");

    dit.set_me("farid").unwrap();
    assert_eq!(dit.me().as_deref(), Some("farid"));
    // Survives a reopen: it is the clone's setting, not the process's.
    assert_eq!(
        Dit::open(tmp.path()).unwrap().me().as_deref(),
        Some("farid")
    );
    // The surrounding whitespace is not part of the alias.
    dit.set_me("  budi ").unwrap();
    assert_eq!(dit.me().as_deref(), Some("budi"));

    // An alias that could not name a comment file is refused, so a later
    // comment never fails on it.
    for bad in ["", "   ", "Farid", "far id", "../x"] {
        let err = dit.set_me(bad).unwrap_err();
        assert!(matches!(err, DitError::Refuse(_)), "{bad:?}: {err}");
    }
    assert_eq!(
        dit.me().as_deref(),
        Some("budi"),
        "a refusal changes nothing"
    );
    // The setting is not workspace data: the tree stays clean.
    assert!(Repo::open(tmp.path()).unwrap().is_clean().unwrap());
}

#[test]
fn the_watcher_signals_external_commits_and_ignores_own_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let id = issue_with(&mut dit, "Watched", Default::default());
    let dit = std::sync::Arc::new(std::sync::Mutex::new(dit));
    let rx = spawn_watcher(std::sync::Arc::clone(&dit));

    // An external commit: the watcher must refresh and signal once.
    let path = {
        let dit = dit.lock().unwrap();
        tmp.path().join(dit.get(id.as_str()).unwrap().unwrap().path)
    };
    let edited = std::fs::read_to_string(&path)
        .unwrap()
        .replace("status: todo", "status: review");
    std::fs::write(&path, edited).unwrap();
    let repo = dit_vcs::Repo::open(tmp.path()).unwrap();
    let rel = path
        .strip_prefix(tmp.path())
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    repo.add(&rel).unwrap();
    repo.commit("external change").unwrap();

    rx.recv_timeout(std::time::Duration::from_secs(10))
        .expect("an external commit signals exactly once");
    assert!(
        rx.recv_timeout(std::time::Duration::from_millis(750))
            .is_err(),
        "one commit, one signal"
    );
    {
        let mut dit = dit.lock().unwrap();
        assert_eq!(
            dit.get(id.as_str()).unwrap().unwrap().issue.status,
            "review",
            "the watcher refreshed the index"
        );

        // An own-process write: the watermark already moved in absorb_commit,
        // so the watcher has nothing to say.
        let mut tx = dit.transaction("farid").unwrap();
        tx.set_fields(
            &id,
            dit_core::FieldPatch {
                status: Some("done".into()),
                ..Default::default()
            },
        )
        .unwrap();
        tx.commit("own write").unwrap();
    }
    // Own writes are announced by the write path immediately; the watcher
    // adds at most one further coalesced frame for the same commit (a
    // refetch hint — it can never loop, frames cause no writes).
    let mut extra = 0;
    while rx
        .recv_timeout(std::time::Duration::from_millis(1200))
        .is_ok()
    {
        extra += 1;
        assert!(extra <= 1, "one commit, at most one watcher frame on top");
    }
}

#[test]
fn opening_self_heals_an_empty_or_version_bumped_index() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let mut tx = dit.transaction("farid").unwrap();
    let id = tx.create_issue(draft("Survivor")).unwrap();
    tx.commit("create").unwrap();

    // The upgrade scenario: the version bump (or a lost clone cache) leaves
    // a dropped database. Opening must rebuild it before the first read —
    // found live when a workspace moved to the index-v5 binary and every read
    // answered empty until an explicit `dit reindex`.
    drop(dit);
    std::fs::remove_file(tmp.path().join(".dit-cache/index.sqlite")).unwrap();
    let dit = Dit::open(tmp.path()).unwrap();
    assert!(
        dit.get(id.as_str()).unwrap().is_some(),
        "open rebuilds a missing index before reads"
    );
    assert_eq!(dit.query("", None).unwrap().len(), 1);
}

/// A write whose commit fails must leave nothing behind — not in the working
/// tree, and not in git's index either. Found in use: a comment whose commit
/// failed ("Author identity unknown") was reported as failed, rolled back on
/// disk, but stayed staged; the next comment's commit swept it in, and the
/// working tree no longer matched HEAD.
// Unix only: the refusing hook needs an executable bit.
#[cfg(unix)]
#[test]
fn a_failed_commit_leaves_nothing_staged_for_the_next_one() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let mut tx = dit.transaction("farid").unwrap();
    let id = tx.create_issue(draft("Login timeout")).unwrap();
    tx.commit("create").unwrap();

    // Any commit failure will do; a refusing hook is the deterministic one.
    let hook = tmp.path().join(".git/hooks/pre-commit");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut tx = dit.transaction("farid").unwrap();
    tx.comment(&id, "farid", None, "this one fails").unwrap();
    assert!(tx.commit("comment that fails").is_err());

    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(tmp.path())
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    assert_eq!(
        git(&["status", "--porcelain"]),
        "",
        "nothing staged, nothing changed"
    );

    std::fs::remove_file(&hook).unwrap();
    let mut tx = dit.transaction("farid").unwrap();
    tx.comment(&id, "farid", None, "this one lands").unwrap();
    tx.commit("comment that lands").unwrap();
    let files = git(&["show", "--name-only", "--format=", "HEAD"]);
    assert_eq!(files.lines().count(), 1, "only its own comment:\n{files}");
    assert_eq!(git(&["status", "--porcelain"]), "");
    let comments = dit.comments(&id).unwrap();
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0].body.trim(), "this one lands");
}

/// Every derivation reads the whole workspace, not the 500-issue page a
/// listing shows a person. A flow, a lane, readiness, the board and the
/// generated index each silently dropped every issue past the page.
#[test]
fn a_workspace_past_one_page_of_issues_is_read_whole() {
    const TOTAL: usize = 501; // one past the 500-issue page of a listing
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let mut tx = dit.transaction("farid").unwrap();
    for n in 0..TOTAL {
        let mut issue = crate::draft(&format!("Issue {n}"));
        issue.status = Some("todo".into());
        issue.lane = Some("backend".into());
        issue.flows = vec!["big".into()];
        tx.create_issue(issue).unwrap();
    }
    tx.commit("a big workspace").unwrap();
    assert_eq!(
        dit.query("", None).unwrap().len(),
        500,
        "a listing is still a page"
    );

    let flows = dit.flows().unwrap();
    assert_eq!(
        flows.iter().map(|f| f.issues).sum::<usize>(),
        TOTAL,
        "flows"
    );
    assert_eq!(
        dit.flow_board(Some("big")).unwrap().nodes.len(),
        TOTAL,
        "flow board"
    );
    assert_eq!(
        dit.lane_counts().unwrap(),
        [("backend".to_owned(), TOTAL)],
        "lanes"
    );
    assert_eq!(dit.ready(None, None).unwrap().len(), TOTAL, "ready");
    let on_board: usize = dit
        .board()
        .unwrap()
        .columns
        .iter()
        .map(|c| c.issues.len())
        .sum();
    assert_eq!(on_board, TOTAL, "board");

    dit.build_docs_index().unwrap();
    let index = std::fs::read_to_string(tmp.path().join("issues/README.md")).unwrap();
    let rows = (0..TOTAL)
        .filter(|n| index.contains(&format!("[Issue {n}](")))
        .count();
    assert_eq!(rows, TOTAL, "the generated index");
}
