//! Many machines, one workspace (ADR 0036): sync and the write lock, what
//! arrived in a sync, and waiting for a condition another machine satisfies.

use std::time::{Duration, Instant};

use dit_core::DitError;
use dit_vcs::Repo;

use crate::{issue_with, sync_opts, two_machines};

/// Hold the write lock as another process would — by its file — and release
/// it after `after` from a second thread. The thread returns the HEAD it saw
/// just before releasing, so a test can tell what ran while the lock was held.
fn hold_lock_for(
    dir: &std::path::Path,
    holder: &str,
    after: Duration,
) -> std::thread::JoinHandle<String> {
    let lock = dir.join(".dit-cache/write.lock");
    std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
    std::fs::write(&lock, format!("{holder}\n")).unwrap();
    let repo = Repo::open(dir).unwrap();
    std::thread::spawn(move || {
        std::thread::sleep(after);
        let head = repo.head().unwrap();
        std::fs::remove_file(lock).unwrap();
        head
    })
}

#[test]
fn a_sync_with_commits_to_rebase_waits_for_a_writer_holding_the_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, mut pc) = two_machines(tmp.path());
    issue_with(&mut mac, "API endpoint", Default::default());
    assert_eq!(mac.sync(sync_opts()).unwrap().pushed, 1);

    // A writer on the desktop is mid-commit when the sync arrives with a
    // commit to rebase onto: the rebase must not run underneath it.
    let before = Repo::open(&tmp.path().join("pc")).unwrap().head().unwrap();
    let releaser = hold_lock_for(
        &tmp.path().join("pc"),
        "farid-pc",
        Duration::from_millis(1500),
    );
    let report = pc.sync(sync_opts()).unwrap();
    let head_while_held = releaser.join().unwrap();

    assert_eq!(report.pulled, 1, "{report:?}");
    assert_eq!(
        head_while_held, before,
        "the rebase moved HEAD while another process held the write lock"
    );
}

#[test]
fn a_sync_with_nothing_to_rebase_pushes_without_taking_the_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let (_mac, mut pc) = two_machines(tmp.path());
    issue_with(&mut pc, "UI page", Default::default());

    // Fetch and push run outside the lock: a writer holding it for a long
    // time does not hold up a push of what is already committed.
    let lock = tmp.path().join("pc/.dit-cache/write.lock");
    std::fs::write(&lock, "farid-pc\n").unwrap();
    let started = Instant::now();
    let report = pc.sync(sync_opts()).unwrap();

    assert_eq!(report.pushed, 1, "{report:?}");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "push waited for the lock ({:?})",
        started.elapsed()
    );
    assert_eq!(
        std::fs::read_to_string(&lock).unwrap(),
        "farid-pc\n",
        "the writer's lock is untouched"
    );
}

#[test]
fn a_writer_waits_for_a_sync_holding_the_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, _pc) = two_machines(tmp.path());

    // A sync's rebase is short; an agent's write arriving during it waits
    // instead of failing as busy.
    let release = Duration::from_millis(300);
    let releaser = hold_lock_for(&tmp.path().join("mac"), "dit sync", release);
    let started = Instant::now();
    let tx = mac.transaction("farid-mac");
    let _ = releaser.join().unwrap();

    assert!(tx.is_ok(), "{:?}", tx.err());
    assert!(started.elapsed() >= release, "{:?}", started.elapsed());
}

#[test]
fn a_writer_still_fails_at_once_when_another_writer_holds_the_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, _pc) = two_machines(tmp.path());
    let releaser = hold_lock_for(
        &tmp.path().join("mac"),
        "farid-other",
        Duration::from_secs(2),
    );

    let started = Instant::now();
    let err = mac.transaction("farid-mac").err();
    let elapsed = started.elapsed();
    let _ = releaser.join().unwrap();

    match err {
        Some(DitError::Busy { held_by }) => assert_eq!(held_by, "farid-other"),
        other => panic!("expected Busy, got {other:?}"),
    }
    assert!(elapsed < Duration::from_secs(1), "{elapsed:?}");
}
