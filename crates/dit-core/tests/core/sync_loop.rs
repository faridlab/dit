//! The background sync loop (ADR 0036): one per workspace a machine has
//! switched on, run by the server's supervisor or by `dit sync --watch`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dit_core::{Dit, DitError, Registry, SyncLoop, SyncState};
use dit_vcs::Repo;

#[cfg(unix)]
use crate::commit_outside_dit;
use crate::{ai_workspace, issue_with, stop_a_rebase, sync_opts, two_machines, workspace};

/// Poll the loop about as the supervisor does, until `want` matches a state
/// it reports or `within` runs out. Returns every state seen.
fn poll_until(
    sync: &mut SyncLoop,
    within: Duration,
    want: impl Fn(&SyncState) -> bool,
) -> Vec<SyncState> {
    let deadline = Instant::now() + within;
    let mut seen = Vec::new();
    while Instant::now() < deadline {
        if let Some(state) = sync.poll() {
            let done = want(&state);
            seen.push(state);
            if done {
                return seen;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("no matching state within {within:?}; saw {seen:?}");
}

#[test]
fn a_loop_pulls_what_another_machine_pushed() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, _pc) = two_machines(tmp.path());
    issue_with(&mut mac, "API endpoint", Default::default());
    mac.sync(sync_opts()).unwrap();

    let mut sync = SyncLoop::new(&tmp.path().join("pc"), Duration::from_millis(200));
    poll_until(&mut sync, Duration::from_secs(10), |s| {
        matches!(s, SyncState::Synced { pulled: 1, .. })
    });
    let pc = Dit::open(&tmp.path().join("pc")).unwrap();
    assert_eq!(pc.count("", None).unwrap(), 1, "the index caught up too");
}

#[test]
fn a_local_commit_goes_out_soon_without_waiting_a_full_interval() {
    let tmp = tempfile::tempdir().unwrap();
    let (_mac, _pc) = two_machines(tmp.path());
    let pc_dir = tmp.path().join("pc");
    let mut sync = SyncLoop::new(&pc_dir, Duration::from_secs(600));
    // The first poll syncs at once; the next one is ten minutes away.
    poll_until(&mut sync, Duration::from_secs(10), |s| {
        matches!(s, SyncState::Synced { .. })
    });

    // An AI session commits on this machine…
    let mut session = Dit::open(&pc_dir).unwrap();
    issue_with(&mut session, "UI page", Default::default());
    // …and it is pushed within seconds, not ten minutes.
    poll_until(&mut sync, Duration::from_secs(10), |s| {
        matches!(s, SyncState::Synced { pushed: 1, .. })
    });
}

#[test]
fn a_loop_says_what_holds_it_up_and_keeps_going() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, _pc) = two_machines(tmp.path());
    issue_with(&mut mac, "API endpoint", Default::default());
    mac.sync(sync_opts()).unwrap();
    let pc_dir = tmp.path().join("pc");
    std::fs::write(pc_dir.join("notes.tmp"), "scratch\n").unwrap();

    let mut sync = SyncLoop::new(&pc_dir, Duration::from_millis(200));
    poll_until(
        &mut sync,
        Duration::from_secs(10),
        |s| matches!(s, SyncState::Dirty(files) if files.contains("notes.tmp")),
    );
    // Once the stray file is gone, the same loop syncs.
    std::fs::remove_file(pc_dir.join("notes.tmp")).unwrap();
    poll_until(&mut sync, Duration::from_secs(10), |s| {
        matches!(s, SyncState::Synced { pulled: 1, .. })
    });
}

#[test]
fn a_loop_in_a_workspace_without_a_remote_says_so() {
    let tmp = tempfile::tempdir().unwrap();
    drop(workspace(tmp.path()));
    let mut sync = SyncLoop::new(tmp.path(), Duration::from_millis(200));
    poll_until(&mut sync, Duration::from_secs(5), |s| {
        matches!(s, SyncState::NoRemote)
    });
}

#[test]
fn a_loop_stamps_what_dit_wait_reads() {
    let tmp = tempfile::tempdir().unwrap();
    let (_mac, _pc) = two_machines(tmp.path());
    let pc_dir = tmp.path().join("pc");
    let mut sync = SyncLoop::new(&pc_dir, Duration::from_millis(200));
    poll_until(&mut sync, Duration::from_secs(10), |s| {
        matches!(s, SyncState::Synced { .. })
    });

    let stamp: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(pc_dir.join(".dit-cache/sync.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(stamp["pid"].as_u64(), Some(u64::from(std::process::id())));
    assert!(stamp["at"].as_u64().is_some(), "{stamp}");
    assert_eq!(stamp["state"].as_str(), Some("synced"), "{stamp}");
}

/// Both machines changed the status of one issue and `mac` pushed first, so
/// the next sync of `pc` collides: no merge driver settles anything here.
/// Returns the issue. Unix-only — the failing driver is `/usr/bin/false`.
#[cfg(unix)]
fn collide(root: &std::path::Path, mac: &mut Dit, pc: &mut Dit) -> dit_core::IssueId {
    let id = issue_with(mac, "API endpoint", Default::default());
    mac.sync(sync_opts()).unwrap();
    pc.sync(sync_opts()).unwrap();
    for dir in ["mac", "pc"] {
        Repo::open(&root.join(dir))
            .unwrap()
            .configure_merge_driver("/usr/bin/false %O %A %B")
            .unwrap();
    }
    for (dit, me, to) in [
        (&mut *mac, "farid-mac", "in_progress"),
        (&mut *pc, "farid-pc", "cancelled"),
    ] {
        let mut tx = dit.transaction(me).unwrap();
        let patch = dit_core::FieldPatch {
            status: Some(to.into()),
            ..Default::default()
        };
        tx.set_fields(&id, patch).unwrap();
        tx.commit("update").unwrap();
    }
    mac.sync(sync_opts()).unwrap();
    id
}

#[cfg(unix)]
#[test]
fn a_write_during_a_stopped_rebase_is_refused_and_says_what_to_do() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, mut pc) = two_machines(tmp.path());
    collide(tmp.path(), &mut mac, &mut pc);
    assert!(!pc.sync(sync_opts()).unwrap().needs_human.is_empty());
    let repo = Repo::open(&tmp.path().join("pc")).unwrap();
    let before = repo.git(&["status", "--porcelain"]).unwrap();

    let refused = pc.transaction("farid-pc").map(drop).unwrap_err();
    assert!(
        matches!(&refused, DitError::Refuse(why) if why.contains("nothing was saved")),
        "{refused:?}"
    );
    assert_eq!(repo.git(&["status", "--porcelain"]).unwrap(), before);
}

/// A conflict left mid-rebase is a person's to resolve: the loop reports it
/// and does not touch the repository. Unix-only — the failing driver is
/// `/usr/bin/false`.
#[cfg(unix)]
#[test]
fn a_loop_leaves_a_conflict_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, mut pc) = two_machines(tmp.path());
    collide(tmp.path(), &mut mac, &mut pc);
    assert!(!pc.sync(sync_opts()).unwrap().needs_human.is_empty());
    drop(pc);

    let pc_dir = tmp.path().join("pc");
    let repo = Repo::open(&pc_dir).unwrap();
    let mid_rebase = repo.head().unwrap();
    let mut sync = SyncLoop::new(&pc_dir, Duration::from_millis(200));
    poll_until(
        &mut sync,
        Duration::from_secs(5),
        |s| matches!(s, SyncState::NeedsHuman(paths) if paths.len() == 1),
    );
    assert!(
        repo.rebase_in_progress(),
        "the loop must not abort the rebase"
    );
    assert_eq!(repo.head().unwrap(), mid_rebase);
}

/// Poll a team server's loop until it reports a held sync.
#[cfg(unix)]
fn poll_until_held(sync: &mut SyncLoop) -> dit_core::HeldCommits {
    let seen = poll_until(sync, Duration::from_secs(10), |s| {
        matches!(s, SyncState::Held(..))
    });
    match seen.last() {
        Some(SyncState::Held(held, _)) => held.clone(),
        other => panic!("not held: {other:?}"),
    }
}

/// A team server is nobody's desk (ADR 0040): a collision must not stop the
/// people who save there.
#[cfg(unix)]
#[test]
fn a_holding_loop_keeps_the_workspace_writable_after_a_conflict() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, mut pc) = two_machines(tmp.path());
    let id = collide(tmp.path(), &mut mac, &mut pc);
    let pc_dir = tmp.path().join("pc");
    let mut sync = SyncLoop::new(&pc_dir, Duration::from_millis(200)).holding();
    let held = poll_until_held(&mut sync);
    assert_eq!((held.commits, &held.push_error), (1, &None));

    issue_with(&mut pc, "Saved while held", Default::default());
    assert_eq!(pc.count("", None).unwrap(), 2);
    let kept = pc.get(id.as_str()).unwrap().unwrap();
    assert_eq!(kept.issue.status, "cancelled", "its own version stays");
    poll_until(
        &mut sync,
        Duration::from_secs(10),
        |s| matches!(s, SyncState::Held(h, _) if h.commits == 2 && h.push_error.is_none()),
    );
    let repo = Repo::open(&pc_dir).unwrap();
    assert_eq!(
        repo.remote_tip("origin", &held.branch).unwrap(),
        Some(repo.head().unwrap())
    );
}

#[cfg(unix)]
#[test]
fn a_holding_loop_catches_up_once_the_held_branch_is_merged() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, mut pc) = two_machines(tmp.path());
    let id = collide(tmp.path(), &mut mac, &mut pc);
    let mut sync = SyncLoop::new(&tmp.path().join("pc"), Duration::from_millis(200)).holding();
    let held = poll_until_held(&mut sync);

    // A developer merges the branch and keeps the server's side.
    let dev = Repo::open(&tmp.path().join("mac")).unwrap();
    dev.fetch("origin", &held.branch).unwrap();
    assert!(dev.git(&["merge", "FETCH_HEAD"]).is_err(), "it collides");
    dev.git(&["checkout", "--theirs", "."]).unwrap();
    dev.add(".").unwrap();
    dev.commit("merge what the server held").unwrap();
    dev.push("origin", "main").unwrap();

    poll_until(&mut sync, Duration::from_secs(10), |s| {
        matches!(s, SyncState::Synced { .. })
    });
    let repo = Repo::open(&tmp.path().join("pc")).unwrap();
    assert_eq!(repo.head().unwrap(), dev.head().unwrap());
    assert_eq!(repo.remote_tip("origin", &held.branch).unwrap(), None);
    let pc = Dit::open(&tmp.path().join("pc")).unwrap();
    let issue = pc.get(id.as_str()).unwrap().unwrap();
    assert_eq!(issue.issue.status, "cancelled");
}

#[cfg(unix)]
#[test]
fn a_held_sync_needs_attention() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, mut pc) = two_machines(tmp.path());
    collide(tmp.path(), &mut mac, &mut pc);
    let pc_dir = tmp.path().join("pc");
    let mut sync = SyncLoop::new(&pc_dir, Duration::from_secs(600)).holding();
    let held = poll_until_held(&mut sync);

    let last = dit_core::last_sync_of(&pc_dir).unwrap();
    assert_eq!(last.state, "held");
    assert!(last.needs_attention());
    assert!(last.detail.contains(&held.branch), "{}", last.detail);
    let file = held.paths[0].display().to_string();
    assert!(last.detail.contains(&file), "{}", last.detail);
}

/// What an admin reads first says no git; git's own words follow it.
#[test]
fn what_a_held_sync_says_is_for_an_admin() {
    let mut held = dit_core::HeldCommits {
        branch: "dit-held/abf65a564742".into(),
        commits: 3,
        paths: vec!["docs/plan.md".into()],
        against: "e3b0c44298fc".into(),
        push_error: None,
    };
    let sent = SyncState::Held(held.clone(), vec![]).detail();
    assert!(
        sent.starts_with("3 changes made on this server wait"),
        "{sent}"
    );
    held.commits = 1;
    held.push_error = Some("the forge refused\n`git push` failed:\n[remote rejected]".into());
    let stuck = SyncState::Held(held, vec!["Also this.".into()]).detail();
    let (plain, git) = stuck.split_once('\n').unwrap();
    assert!(
        plain.starts_with("1 change made on this server could not"),
        "{plain}"
    );
    assert!(plain.contains("the forge refused"), "{plain}");
    assert!(plain.ends_with(" Also this."), "{plain}");
    assert!(git.contains("[remote rejected]"), "{git}");
    for text in [sent.as_str(), plain] {
        assert!(text.contains("dit-held/abf65a564742") && text.contains("docs/plan.md"));
        for word in ["commit", "rebase", "conflict"] {
            assert!(!text.contains(word), "`{word}` in: {text}");
        }
    }
}

/// The first rebase of a sync was clean and moved HEAD; then the push lost a
/// race and the second rebase collided. What the first one brought is there.
#[cfg(unix)]
#[test]
fn a_race_that_ends_held_still_updates_the_index() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, mut pc) = two_machines(tmp.path());
    collide(tmp.path(), &mut mac, &mut pc);
    // The change that collides is on its way, but not there yet.
    let dev = Repo::open(&tmp.path().join("mac")).unwrap();
    let colliding = dev.head().unwrap();
    dev.git(&["push", "--force", "origin", "HEAD~1:main"])
        .unwrap();
    dev.git(&["reset", "--hard", "HEAD~1"]).unwrap();
    issue_with(&mut mac, "Arrives first", Default::default());
    dev.push("origin", "main").unwrap();

    let mut opts = dit_core::SyncOptions {
        on_conflict: dit_core::OnConflict::Hold,
        ..sync_opts()
    };
    let mut raced = false;
    opts.after_fetch = Some(Box::new(move || {
        if !std::mem::replace(&mut raced, true) {
            dev.git(&["cherry-pick", &colliding]).unwrap();
            dev.push("origin", "main").unwrap();
        }
    }));
    let report = pc.sync(opts).unwrap();
    assert!(report.held.is_some(), "{report:?}");
    assert_eq!(report.pulled, 1, "{report:?}");
    assert_eq!(pc.count("", None).unwrap(), 2, "the arrival is listed");
}

#[test]
fn the_supervisor_syncs_only_the_workspaces_switched_on() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, _pc) = two_machines(tmp.path());
    let bare = tmp.path().join("remote.git");
    let other = tmp.path().join("pc-off");
    Repo::clone(&bare, &other)
        .unwrap()
        .set_identity("DIT Test", "dit@test.local")
        .unwrap();
    let off_before = Repo::open(&other).unwrap().head().unwrap();

    let config = tmp.path().join("config");
    let mut registry = Registry::load(&config).unwrap();
    registry
        .add(Some("on"), &tmp.path().join("pc"), false)
        .unwrap();
    registry.add(Some("off"), &other, false).unwrap();
    registry.set_sync("on", Some(1)).unwrap();

    issue_with(&mut mac, "API endpoint", Default::default());
    mac.sync(sync_opts()).unwrap();
    let pushed = Repo::open(&tmp.path().join("mac")).unwrap().head().unwrap();

    let stop = Arc::new(AtomicBool::new(false));
    let supervisor = dit_core::sync_loop::supervise(config, Arc::clone(&stop), None).unwrap();
    let on = Repo::open(&tmp.path().join("pc")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while on.head().unwrap() != pushed && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    stop.store(true, Ordering::Relaxed);
    supervisor.join().unwrap();

    assert_eq!(on.head().unwrap(), pushed, "the switched-on clone pulled");
    assert_eq!(
        Repo::open(&other).unwrap().head().unwrap(),
        off_before,
        "a clone with sync off is left alone"
    );
}

/// `dit serve` holds in the clones under its own folder. Every other server,
/// and a clone somewhere else in the list, is left to the person at it.
#[cfg(unix)]
#[test]
fn only_a_team_server_holds_and_only_under_its_own_folder() {
    for (served, state) in [
        (Some("."), "held"),
        (Some("elsewhere"), "needs a human"),
        (None, "needs a human"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let (mut mac, mut pc) = two_machines(tmp.path());
        collide(tmp.path(), &mut mac, &mut pc);
        drop(pc);
        let pc_dir = tmp.path().join("pc");
        let served = served.map(|folder| tmp.path().join(folder));
        if let Some(folder) = &served {
            std::fs::create_dir_all(folder).unwrap();
        }
        let holds = state == "held";
        let config = tmp.path().join("config");
        let mut registry = Registry::load(&config).unwrap();
        registry.add(Some("pc"), &pc_dir, false).unwrap();
        registry.set_sync("pc", Some(1)).unwrap();

        let stop = Arc::new(AtomicBool::new(false));
        let supervisor = dit_core::sync_loop::supervise(config, Arc::clone(&stop), served).unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        while dit_core::last_sync_of(&pc_dir).is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        stop.store(true, Ordering::Relaxed);
        supervisor.join().unwrap();

        assert_eq!(dit_core::last_sync_of(&pc_dir).unwrap().state, state);
        let stopped = Repo::open(&pc_dir).unwrap().rebase_in_progress();
        assert_eq!(stopped, !holds);
    }
}

/// The other process of the test below. Does nothing in an ordinary run.
#[cfg(unix)]
#[test]
fn sync_until_killed() {
    if let Some(dir) = std::env::var_os("DIT_TEST_SYNC_UNTIL_KILLED") {
        let _ = Dit::open(dir.as_ref()).unwrap().sync(sync_opts());
    }
}

/// The server was killed in the middle of a rebase, with the write lock in
/// its hands: after the restart nobody has to repair anything.
#[cfg(unix)]
#[test]
fn a_server_killed_in_the_middle_of_a_rebase_recovers_by_itself() {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::process::CommandExt;
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, mut pc) = two_machines(tmp.path());
    collide(tmp.path(), &mut mac, &mut pc);
    let pc_dir = tmp.path().join("pc");
    let repo = Repo::open(&pc_dir).unwrap();
    // A merge driver that never finishes keeps the rebase where it is.
    let (driver, reached) = (tmp.path().join("slow.sh"), tmp.path().join("reached"));
    let script = format!("#!/bin/sh\ntouch '{}'\nsleep 60\n", reached.display());
    std::fs::write(&driver, script).unwrap();
    std::fs::set_permissions(&driver, std::fs::Permissions::from_mode(0o755)).unwrap();
    repo.configure_merge_driver(&format!("{} %O %A %B", driver.display()))
        .unwrap();

    std::fs::create_dir_all(pc_dir.join(".git/info")).unwrap();
    std::fs::write(pc_dir.join(".git/info/attributes"), "*.md merge=dit-md\n").unwrap();

    // Its own group, so git and the driver die with it, as in a service.
    let mut server = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "sync_loop::sync_until_killed"])
        .env("DIT_TEST_SYNC_UNTIL_KILLED", &pc_dir)
        .stdout(std::process::Stdio::null())
        .process_group(0)
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while !reached.exists() {
        assert!(Instant::now() < deadline, "the rebase never started");
        std::thread::sleep(Duration::from_millis(20));
    }
    let killed = std::process::Command::new("kill")
        .args(["-9", "--", &format!("-{}", server.id())])
        .status()
        .unwrap();
    assert!(killed.success());
    server.wait().unwrap();
    assert!(repo.rebase_in_progress());
    assert!(pc_dir.join(".dit-cache/write.lock").exists());

    repo.configure_merge_driver("/usr/bin/false %O %A %B")
        .unwrap();
    // git died too and leaves its own lock. It is not touched until no git
    // that server started can still be running.
    let lock = pc_dir.join(".git/index.lock");
    assert!(lock.exists());
    let mut sync = SyncLoop::new(&pc_dir, Duration::from_millis(200)).holding();
    let state = sync.poll().unwrap();
    assert!(matches!(state, SyncState::Failed(_)), "{state:?}");
    assert!(lock.exists());
    minutes_pass(&pc_dir);
    poll_until_held(&mut sync);
    issue_with(&mut pc, "Saved after the restart", Default::default());
}

/// An operator commits in the server's clone by hand and takes minutes over
/// the message. git keeps its lock on the index all that time, and a sync or
/// a restart of the server must not take it away: git could not write the
/// index, and the next save would commit the old one over the operator's.
#[cfg(unix)]
#[test]
fn a_commit_with_an_open_editor_keeps_its_lock_and_its_change() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let (_mac, mut pc) = two_machines(tmp.path());
    let pc_dir = tmp.path().join("pc");
    commit_outside_dit(&pc_dir, "plan.md", Some("before\n"));
    let mut sync = SyncLoop::new(&pc_dir, Duration::from_millis(1)).holding();
    poll_until(&mut sync, Duration::from_secs(5), |s| {
        matches!(s, SyncState::Synced { .. })
    });

    let (editor, saved) = (tmp.path().join("editor.sh"), tmp.path().join("saved"));
    let script = format!(
        "#!/bin/sh\nwhile [ ! -e '{}' ]; do sleep 0.05; done\necho by hand > \"$1\"\n",
        saved.display()
    );
    std::fs::write(&editor, script).unwrap();
    std::fs::set_permissions(&editor, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(pc_dir.join("plan.md"), "after\n").unwrap();
    let mut git = std::process::Command::new("git")
        .args(["commit", "-q", "-a"])
        .env("GIT_EDITOR", &editor)
        .current_dir(&pc_dir)
        .spawn()
        .unwrap();
    let lock = pc_dir.join(".git/index.lock");
    let deadline = Instant::now() + Duration::from_secs(20);
    while !std::fs::metadata(&lock).is_ok_and(|m| m.len() > 0) {
        assert!(Instant::now() < deadline, "git never took its lock");
        std::thread::sleep(Duration::from_millis(20));
    }
    minutes_pass(&pc_dir);

    let restarted = SyncLoop::new(&pc_dir, Duration::from_millis(1)).holding();
    for mut sync in [sync, restarted] {
        std::thread::sleep(Duration::from_millis(10));
        let state = sync.poll().unwrap();
        assert!(lock.exists(), "{state:?}");
        assert!(state.detail().contains("index.lock"), "{state:?}");
        assert!(dit_core::last_sync_of(&pc_dir).unwrap().needs_attention());
    }

    std::fs::write(&saved, "").unwrap();
    assert!(git.wait().unwrap().success());
    issue_with(&mut pc, "Saved after it", Default::default());
    let repo = Repo::open(&pc_dir).unwrap();
    assert_eq!(repo.git(&["show", "HEAD:plan.md"]).unwrap().trim(), "after");
}

/// Everything in the clone that has to do with a killed or a slow git is two
/// minutes older than it was.
#[cfg(unix)]
fn minutes_pass(dir: &std::path::Path) {
    let ago = Duration::from_secs(120);
    let mut files = vec![dir.join(".git/index.lock")];
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with(".merge_file_")
        {
            files.push(entry.path());
        }
    }
    for file in files.iter().filter(|f| f.exists()) {
        let file = std::fs::File::options().write(true).open(file).unwrap();
        let made = file.metadata().unwrap().modified().unwrap();
        file.set_modified(made - ago).unwrap();
    }
    let dead = dir.join(".dit-cache/write.lock.dead");
    if let Ok(times) = std::fs::read_to_string(&dead) {
        let earlier: Vec<String> = times
            .split_whitespace()
            .map(|t| (t.parse::<u128>().unwrap() - ago.as_nanos()).to_string())
            .collect();
        std::fs::write(&dead, earlier.join(" ")).unwrap();
    }
}

/// A lock nobody can recognise as left behind — an older DIT's, or one on a
/// file system without locks — stops every save. That is said, whether or
/// not the forge has anything new.
#[test]
fn a_lock_held_for_minutes_needs_attention() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, _pc) = two_machines(tmp.path());
    let pc_dir = tmp.path().join("pc");
    let lock = pc_dir.join(".dit-cache/write.lock");
    std::fs::write(&lock, "farid\n").unwrap();
    let mut sync = SyncLoop::new(&pc_dir, Duration::from_millis(1)).holding();
    poll_until(&mut sync, Duration::from_secs(5), |s| {
        matches!(s, SyncState::Synced { .. })
    });

    std::fs::File::options()
        .write(true)
        .open(&lock)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(600))
        .unwrap();
    for arrives in [false, true] {
        if arrives {
            issue_with(&mut mac, "Arrives", Default::default());
            mac.sync(sync_opts()).unwrap();
        }
        std::thread::sleep(Duration::from_millis(10));
        let state = sync.poll().unwrap();
        assert!(state.detail().contains("farid"), "{state:?}");
        assert!(state.detail().contains("write.lock"), "{state:?}");
        assert!(dit_core::last_sync_of(&pc_dir).unwrap().needs_attention());
    }
}

/// Another process stamped a sync a moment ago, and the interval is long.
/// Every save fails until the undo, so that does not wait its turn.
#[cfg(unix)]
#[test]
fn a_holding_loop_undoes_a_stopped_rebase_even_when_another_process_syncs() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, mut pc) = two_machines(tmp.path());
    collide(tmp.path(), &mut mac, &mut pc);
    assert!(!pc.sync(sync_opts()).unwrap().needs_human.is_empty());
    let pc_dir = tmp.path().join("pc");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    std::fs::write(
        pc_dir.join(".dit-cache/sync.json"),
        format!(r#"{{"pid":1,"at":{},"state":"synced"}}"#, now.as_secs()),
    )
    .unwrap();

    let mut sync = SyncLoop::new(&pc_dir, Duration::from_secs(600)).holding();
    let state = sync.poll().unwrap();
    assert!(matches!(state, SyncState::Held(..)), "{state:?}");
}

/// What a sync set aside waits for a person, so it is shown to an admin at
/// every sync, not only logged once.
#[cfg(unix)]
#[test]
fn what_was_set_aside_needs_attention_until_it_is_dealt_with() {
    let tmp = tempfile::tempdir().unwrap();
    let (_mac, _pc) = two_machines(tmp.path());
    let pc_dir = tmp.path().join("pc");
    let repo = Repo::open(&pc_dir).unwrap();
    std::fs::write(pc_dir.join("lost.md"), "lost\n").unwrap();
    repo.add("lost.md").unwrap();
    repo.commit("a change that is nowhere else").unwrap();
    let name = repo.set_aside(&repo.head().unwrap()).unwrap();
    repo.git(&["reset", "--hard", "HEAD~1"]).unwrap();

    let mut sync = SyncLoop::new(&pc_dir, Duration::from_millis(1)).holding();
    for _ in 0..2 {
        std::thread::sleep(Duration::from_millis(10));
        let state = sync.poll().unwrap();
        assert!(state.detail().contains(&name), "{state:?}");
        for word in ["commit", "rebase", "conflict"] {
            assert!(!state.detail().contains(word), "{state:?}");
        }
        assert!(dit_core::last_sync_of(&pc_dir).unwrap().needs_attention());
    }
    repo.git(&["update-ref", "-d", &name]).unwrap();
    std::thread::sleep(Duration::from_millis(10));
    let state = sync.poll().unwrap();
    assert!(matches!(state, SyncState::Synced { .. }), "{state:?}");
}

/// Not only a save: whatever commits would do it on top of the stopped
/// rebase, or put conflict markers into the commit.
#[test]
fn nothing_writes_during_a_stopped_rebase() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = ai_workspace(tmp.path());
    issue_with(&mut dit, "One", Default::default());
    std::fs::write(tmp.path().join("api.json"), SPEC).unwrap();
    let repo = Repo::open(tmp.path()).unwrap();
    repo.add(".").unwrap();
    repo.commit("an API").unwrap();
    stop_a_rebase(tmp.path());
    let before = repo.git(&["status", "--porcelain"]).unwrap();
    let head = repo.head().unwrap();

    let lanes: &[dit_core::LaneSpec] = &[];
    let outcomes = [
        (
            "numbering",
            dit.set_numbering(dit_model::Numbering::OnMerge, "")
                .map(drop),
        ),
        ("index page", dit.build_docs_index().map(drop)),
        (
            "spec",
            dit.morse_register_spec("api", "api.json", None, "farid"),
        ),
        ("lanes", dit.init_workflow(lanes).map(drop)),
        ("guide", dit.write_agent_docs(&Default::default()).map(drop)),
    ];
    for (what, outcome) in outcomes {
        assert!(
            matches!(&outcome, Err(DitError::Refuse(why)) if why.contains("nothing was saved")),
            "{what}: {outcome:?}"
        );
    }
    assert_eq!(repo.head().unwrap(), head);
    assert_eq!(repo.git(&["status", "--porcelain"]).unwrap(), before);
}

const SPEC: &str = r#"{"openapi":"3.0.0","info":{"title":"a","version":"1"},
"paths":{"/x":{"get":{"operationId":"getX","responses":{"200":{"description":"ok"}}}}}}"#;

#[test]
fn doctor_reports_a_background_sync_that_is_stuck() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, _pc) = two_machines(tmp.path());
    issue_with(&mut mac, "API endpoint", Default::default());
    mac.sync(sync_opts()).unwrap();
    let pc_dir = tmp.path().join("pc");
    let sync_line = |dir: &std::path::Path| {
        Dit::open(dir)
            .unwrap()
            .doctor()
            .into_iter()
            .find(|d| d.code == "sync")
    };
    assert!(
        sync_line(&pc_dir).is_none(),
        "nothing to say before any sync"
    );

    std::fs::write(pc_dir.join("notes.tmp"), "scratch\n").unwrap();
    let mut sync = SyncLoop::new(&pc_dir, Duration::from_millis(200));
    poll_until(&mut sync, Duration::from_secs(10), |s| {
        matches!(s, SyncState::Dirty(_))
    });
    let stuck = sync_line(&pc_dir).unwrap();
    assert_eq!(stuck.level, dit_core::DiagnosticLevel::Warn, "{stuck:?}");
    assert!(stuck.message.contains("notes.tmp"), "{stuck:?}");

    std::fs::remove_file(pc_dir.join("notes.tmp")).unwrap();
    poll_until(&mut sync, Duration::from_secs(10), |s| {
        matches!(s, SyncState::Synced { .. })
    });
    let fine = sync_line(&pc_dir).unwrap();
    assert_eq!(fine.level, dit_core::DiagnosticLevel::Ok, "{fine:?}");
}

/// Point a clone's `origin` somewhere else and sync it once: the state's
/// label, what it says, and whether the workspace list flags it.
fn sync_with_origin(dir: &std::path::Path, url: &str) -> (String, String, bool) {
    Repo::open(dir)
        .unwrap()
        .git(&["remote", "set-url", "origin", url])
        .unwrap();
    let state = SyncLoop::new(dir, Duration::from_secs(600)).poll().unwrap();
    let flagged = dit_core::last_sync_of(dir).unwrap().needs_attention();
    (state.label().to_owned(), state.detail(), flagged)
}

#[test]
fn a_network_that_is_down_is_waited_out_and_a_missing_repository_is_not() {
    let tmp = tempfile::tempdir().unwrap();
    let (_mac, _pc) = two_machines(tmp.path());
    let pc = tmp.path().join("pc");

    // Nothing listens on port 1.
    let (label, detail, flagged) = sync_with_origin(&pc, "https://127.0.0.1:1/plan.git");
    assert_eq!((label.as_str(), flagged), ("offline", false), "{detail}");

    let gone = tmp.path().join("gone.git").display().to_string();
    let (label, detail, flagged) = sync_with_origin(&pc, &gone);
    assert_eq!((label.as_str(), flagged), ("cannot sync", true), "{detail}");
    let (plain, git) = detail.split_once('\n').unwrap();
    assert!(plain.contains("does not find the repository"), "{plain}");
    assert!(!plain.contains("fatal"), "{plain}");
    assert!(
        git.contains("does not appear to be a git repository"),
        "git's own words follow, for `dit doctor`: {detail}"
    );
}

/// A forge that takes the fetch and refuses the push — a protected branch —
/// keeps every change on this machine until somebody acts.
#[cfg(unix)]
#[test]
fn a_push_the_forge_refuses_needs_a_person() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let (_mac, mut pc) = two_machines(tmp.path());
    let hook = tmp.path().join("remote.git/hooks/pre-receive");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    issue_with(&mut pc, "Stays here", Default::default());
    let bare = tmp.path().join("remote.git").display().to_string();
    let (label, detail, flagged) = sync_with_origin(&tmp.path().join("pc"), &bare);
    assert_eq!((label.as_str(), flagged), ("cannot sync", true), "{detail}");
    assert!(detail.contains("does not accept changes"), "{detail}");
}
