//! Many machines, one workspace (ADR 0036): sync and the write lock, what
//! arrived in a sync, and waiting for a condition another machine satisfies.

use std::time::{Duration, Instant};

use dit_core::{ClaimOptions, Dit, DitError, IssueId, WaitFor, WaitOptions, WaitOutcome, WaitTick};
use dit_model::FieldPatch;
use dit_vcs::Repo;

use crate::{draft, issue_with, sync_opts, two_machines, workspace};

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

/// A lock file with no holder written yet — the instant between its creation
/// and its content, or a release racing the read — is someone mid-handover,
/// not a reason to give up: the writer tries again rather than failing as
/// busy with an empty name.
#[test]
fn a_writer_waits_through_a_lock_caught_mid_handover() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, _pc) = two_machines(tmp.path());
    let releaser = hold_lock_for(&tmp.path().join("mac"), "", Duration::from_millis(300));
    let tx = mac.transaction("farid-mac");
    let _ = releaser.join().unwrap();
    assert!(tx.is_ok(), "{:?}", tx.err());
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

// -- what arrived ---------------------------------------------------------------

fn create_as(dit: &mut Dit, author: &str, title: &str, patch: FieldPatch) -> IssueId {
    let mut tx = dit.transaction(author).unwrap();
    let id = tx.create_issue(draft(title)).unwrap();
    tx.set_fields(&id, patch).unwrap();
    tx.commit("create").unwrap().unwrap();
    id
}

fn set_status_as(dit: &mut Dit, author: &str, id: &IssueId, status: &str) {
    let mut tx = dit.transaction(author).unwrap();
    tx.set_fields(
        id,
        FieldPatch {
            status: Some(status.into()),
            ..Default::default()
        },
    )
    .unwrap();
    tx.commit("update").unwrap().unwrap();
}

fn head_of(dir: &std::path::Path) -> String {
    Repo::open(dir).unwrap().head().unwrap()
}

#[test]
fn arrivals_name_what_another_machine_finished_and_what_became_ready() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, mut pc) = two_machines(tmp.path());
    let api = create_as(&mut mac, "farid-mac", "API endpoint", Default::default());
    let page = create_as(
        &mut mac,
        "farid-mac",
        "UI page",
        FieldPatch {
            blocked_by: Some(vec![api]),
            ..Default::default()
        },
    );
    mac.sync(sync_opts()).unwrap();
    pc.sync(sync_opts()).unwrap();
    let since = head_of(&tmp.path().join("pc"));

    // The laptop's session finishes the endpoint and says so on the page.
    set_status_as(&mut mac, "farid-mac", &api, "in_progress");
    set_status_as(&mut mac, "farid-mac", &api, "done");
    let mut tx = mac.transaction("farid-mac").unwrap();
    tx.comment(
        &page,
        "farid-mac",
        None,
        "Endpoint is live; the schema is in the PR.",
    )
    .unwrap();
    tx.commit("comment").unwrap().unwrap();
    mac.sync(sync_opts()).unwrap();
    assert_eq!(pc.sync(sync_opts()).unwrap().pulled, 3);

    let arrived = pc.arrivals(&since, Some("farid-pc")).unwrap();
    assert!(!arrived.reset && !arrived.truncated, "{arrived:?}");
    assert_eq!(arrived.commits, 3);

    // Two status moves fold into one: from where it was to where it is.
    assert_eq!(arrived.finished.len(), 1, "{arrived:?}");
    let done = &arrived.finished[0];
    assert_eq!(done.issue, api);
    assert_eq!(done.title, "API endpoint");
    assert_eq!(done.old_value.as_deref(), Some("todo"));
    assert_eq!(done.new_value.as_deref(), Some("done"));
    assert_eq!(done.author, "farid-mac");

    // What the desktop can pick up now.
    let ready: Vec<_> = arrived.now_ready.iter().map(|r| r.issue.issue.id).collect();
    assert_eq!(ready, vec![page]);

    assert_eq!(arrived.comments.len(), 1, "{arrived:?}");
    assert_eq!(arrived.comments[0].issue, page);
    assert_eq!(arrived.comments[0].author, "farid-mac");
    assert!(arrived.comments[0].body.contains("Endpoint is live"));

    // `updated` moved on every write and is no news.
    assert!(arrived.changes.is_empty(), "{:?}", arrived.changes);
}

#[test]
fn arrivals_leave_out_my_own_writes_and_fold_a_new_issue_into_one_entry() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, mut pc) = two_machines(tmp.path());
    let since = head_of(&tmp.path().join("pc"));

    create_as(&mut pc, "farid-pc", "Mine", Default::default());
    let docs = create_as(&mut mac, "farid-mac", "Docs page", Default::default());
    mac.claim(&docs, "farid-mac", ClaimOptions::default())
        .unwrap();
    mac.sync(sync_opts()).unwrap();
    pc.sync(sync_opts()).unwrap();

    let arrived = pc.arrivals(&since, Some("farid-pc")).unwrap();
    let created: Vec<_> = arrived.created.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(created, vec!["Docs page"], "{arrived:?}");
    assert_eq!(arrived.claims.len(), 1, "{arrived:?}");
    assert_eq!(arrived.claims[0].issue, docs);
    assert_eq!(arrived.claims[0].new_value.as_deref(), Some("farid-mac"));
    // A new issue's title, type, status… are the issue, not changes to it.
    assert!(arrived.changes.is_empty(), "{:?}", arrived.changes);

    // Without a `me`, my own writes are news too.
    let everyone = pc.arrivals(&since, None).unwrap();
    assert_eq!(everyone.created.len(), 2, "{everyone:?}");
}

#[test]
fn arrivals_since_a_commit_outside_history_reset_instead_of_failing() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, _pc) = two_machines(tmp.path());
    create_as(&mut mac, "farid-mac", "API endpoint", Default::default());

    let arrived = mac
        .arrivals("0123456789abcdef0123456789abcdef01234567", None)
        .unwrap();
    assert!(arrived.reset, "{arrived:?}");
    assert!(arrived.is_empty(), "{arrived:?}");
}

#[test]
fn arrivals_over_a_long_absence_are_counted_not_listed() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, _pc) = two_machines(tmp.path());
    let since = head_of(&tmp.path().join("mac"));
    create_as(&mut mac, "farid-mac", "API endpoint", Default::default());
    let repo = Repo::open(&tmp.path().join("mac")).unwrap();
    for n in 0..dit_core::ARRIVALS_LIST_LIMIT {
        repo.git(&["commit", "--allow-empty", "-q", "-m", &format!("empty {n}")])
            .unwrap();
    }

    let arrived = mac.arrivals(&since, None).unwrap();
    assert!(arrived.truncated, "{arrived:?}");
    assert_eq!(arrived.commits, dit_core::ARRIVALS_LIST_LIMIT + 1);
    assert!(arrived.created.is_empty(), "{arrived:?}");
}

// -- waiting ----------------------------------------------------------------------

fn wait_opts(me: &str) -> WaitOptions {
    WaitOptions {
        every: Duration::from_millis(100),
        timeout: Some(Duration::from_secs(20)),
        me: Some(me.to_owned()),
        ..WaitOptions::default()
    }
}

fn quiet(_: &WaitTick) {}

#[test]
fn waiting_for_what_already_holds_returns_at_once() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, _pc) = two_machines(tmp.path());
    create_as(&mut mac, "farid-mac", "API endpoint", Default::default());

    // Level, not edge: whatever happened before the call is not missed.
    let started = Instant::now();
    let outcome = mac
        .wait(
            &WaitFor::Ready { lane: None },
            &wait_opts("farid-mac"),
            &mut quiet,
        )
        .unwrap();
    assert!(matches!(outcome, WaitOutcome::Met { .. }), "{outcome:?}");
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn a_wait_wakes_when_another_machine_finishes_the_issue() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, mut pc) = two_machines(tmp.path());
    let api = create_as(&mut mac, "farid-mac", "API endpoint", Default::default());
    let page = create_as(
        &mut mac,
        "farid-mac",
        "UI page",
        FieldPatch {
            blocked_by: Some(vec![api]),
            ..Default::default()
        },
    );
    mac.sync(sync_opts()).unwrap();
    pc.sync(sync_opts()).unwrap();

    let laptop = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        set_status_as(&mut mac, "farid-mac", &api, "done");
        mac.sync(sync_opts()).unwrap();
    });
    let outcome = pc
        .wait(
            &WaitFor::Issue {
                id: api,
                status: None,
            },
            &wait_opts("farid-pc"),
            &mut quiet,
        )
        .unwrap();
    laptop.join().unwrap();

    let WaitOutcome::Met { arrivals } = outcome else {
        panic!("expected the condition to be met, got {outcome:?}");
    };
    assert_eq!(arrivals.finished.len(), 1, "{arrivals:?}");
    assert_eq!(arrivals.finished[0].author, "farid-mac");
    let ready: Vec<_> = arrivals
        .now_ready
        .iter()
        .map(|r| r.issue.issue.id)
        .collect();
    assert_eq!(ready, vec![page]);
}

#[test]
fn a_wait_wakes_on_a_write_by_another_session_on_the_same_machine() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, _pc) = two_machines(tmp.path());
    let api = create_as(&mut mac, "farid-mac", "API endpoint", Default::default());

    let dir = tmp.path().join("mac");
    let other = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        let mut session = Dit::open(&dir).unwrap();
        set_status_as(&mut session, "farid-mac-2", &api, "in_progress");
    });
    let outcome = mac
        .wait(
            &WaitFor::Issue {
                id: api,
                status: Some("in_progress".into()),
            },
            &wait_opts("farid-mac"),
            &mut quiet,
        )
        .unwrap();
    other.join().unwrap();

    let WaitOutcome::Met { arrivals } = outcome else {
        panic!("expected the condition to be met, got {outcome:?}");
    };
    assert_eq!(arrivals.changes.len(), 1, "{arrivals:?}");
    assert_eq!(arrivals.changes[0].author, "farid-mac-2");
}

#[test]
fn a_wait_times_out_when_nothing_comes() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, _pc) = two_machines(tmp.path());
    let opts = WaitOptions {
        timeout: Some(Duration::from_millis(300)),
        ..wait_opts("farid-mac")
    };
    let outcome = mac
        .wait(
            &WaitFor::Ready {
                lane: Some("nobody".into()),
            },
            &opts,
            &mut quiet,
        )
        .unwrap();
    assert!(
        matches!(outcome, WaitOutcome::TimedOut { .. }),
        "{outcome:?}"
    );
}

#[test]
fn a_wait_leaves_syncing_to_a_process_that_already_does() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, mut pc) = two_machines(tmp.path());
    let api = create_as(&mut mac, "farid-mac", "API endpoint", Default::default());
    mac.sync(sync_opts()).unwrap();

    // Another process on the desktop synced a moment ago, and will again.
    let far_future = 32_503_680_000u64;
    std::fs::create_dir_all(tmp.path().join("pc/.dit-cache")).unwrap();
    std::fs::write(
        tmp.path().join("pc/.dit-cache/sync.json"),
        format!("{{\"pid\": 1, \"at\": {far_future}}}"),
    )
    .unwrap();
    let before = head_of(&tmp.path().join("pc"));
    let opts = WaitOptions {
        // Long enough for a first tick on a loaded machine; nothing is fetched
        // however long it waits.
        timeout: Some(Duration::from_secs(3)),
        ..wait_opts("farid-pc")
    };
    let mut deferred = Vec::new();
    let outcome = pc
        .wait(
            &WaitFor::Issue {
                id: api,
                status: None,
            },
            &opts,
            &mut |tick: &WaitTick| deferred.push(format!("{tick:?}")),
        )
        .unwrap();

    assert!(
        matches!(outcome, WaitOutcome::TimedOut { .. }),
        "{outcome:?}"
    );
    assert_eq!(head_of(&tmp.path().join("pc")), before, "it fetched anyway");
    assert!(
        deferred.iter().any(|t| t.contains("another process")),
        "{deferred:?}"
    );
}

#[test]
fn a_wait_for_a_status_the_workflow_does_not_have_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, _pc) = two_machines(tmp.path());
    let api = create_as(&mut mac, "farid-mac", "API endpoint", Default::default());
    let err = mac
        .wait(
            &WaitFor::Issue {
                id: api,
                status: Some("shipped-to-mars".into()),
            },
            &wait_opts("farid-mac"),
            &mut quiet,
        )
        .unwrap_err();
    assert!(matches!(err, DitError::Refuse(_)), "{err:?}");
}

/// A conflict ends the wait: it is the news, and waiting on would hide it.
/// Unix-only because the failing driver is `/usr/bin/false`.
#[cfg(unix)]
#[test]
fn a_wait_stops_on_a_conflict() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, mut pc) = two_machines(tmp.path());
    let api = create_as(&mut mac, "farid-mac", "API endpoint", Default::default());
    mac.sync(sync_opts()).unwrap();
    pc.sync(sync_opts()).unwrap();
    for dir in ["mac", "pc"] {
        Repo::open(&tmp.path().join(dir))
            .unwrap()
            .configure_merge_driver("/usr/bin/false %O %A %B")
            .unwrap();
    }
    set_status_as(&mut mac, "farid-mac", &api, "in_progress");
    mac.sync(sync_opts()).unwrap();
    set_status_as(&mut pc, "farid-pc", &api, "cancelled");

    let outcome = pc
        .wait(
            &WaitFor::Issue {
                id: api,
                status: None,
            },
            &wait_opts("farid-pc"),
            &mut quiet,
        )
        .unwrap();
    let WaitOutcome::NeedsHuman { report, .. } = outcome else {
        panic!("expected the conflict to end the wait, got {outcome:?}");
    };
    assert_eq!(report.needs_human.len(), 1, "{report:?}");
}

#[test]
fn arrivals_since_anything_but_a_commit_id_never_reaches_git() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut mac, _pc) = two_machines(tmp.path());
    create_as(&mut mac, "farid-mac", "API endpoint", Default::default());
    let planted = tmp.path().join("planted");

    // `since` arrives from a browser; a leading `-` would be read as an
    // option by the git it is handed to.
    for since in [
        format!("--output={}", planted.display()),
        "HEAD~1".to_owned(),
        "main".to_owned(),
        String::new(),
    ] {
        let arrived = mac.arrivals(&since, None).unwrap();
        assert!(arrived.reset, "{since}: {arrived:?}");
    }
    assert!(!planted.exists(), "an option reached git");
}

/// Pages and digests arrive too (proposal Part 2, N4.9): a decision another
/// actor added is news with its title, a digest whose source changed in the
/// range went stale, and the writer's own pages are not their own news.
#[test]
fn decisions_added_and_digests_going_stale_arrive() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut dit = workspace(root);
    let governed = issue_with(&mut dit, "Governed work", Default::default());
    let governed_ref = governed.short_ref().as_str().to_owned();
    // A digest taken while the source was v1.
    std::fs::write(root.join("design.html"), "v1").unwrap();
    {
        let repo = Repo::open(root).unwrap();
        repo.add("design.html").unwrap();
        repo.commit("add the source").unwrap();
    }
    let mut tx = dit.transaction("farid").unwrap();
    let source = root.join("design.html");
    tx.write_digest(source.to_str().unwrap(), "design", None)
        .unwrap();
    tx.commit("dit docs digest: design").unwrap();
    let since = Repo::open(root).unwrap().head().unwrap();

    // Another actor adds a decision page and moves the digest's source.
    let repo = Repo::open(root).unwrap();
    repo.set_identity("David", "david@test.local").unwrap();
    std::fs::create_dir_all(root.join("docs/decisions")).unwrap();
    std::fs::write(
        root.join("docs/decisions/use-postgres.md"),
        format!(
            "---\nkind: adr\ntitle: Use Postgres\n---\n\nBecause operational skill beats novelty.\n\nApplies to [[{governed_ref}]].\n"
        ),
    )
    .unwrap();
    std::fs::write(root.join("design.html"), "v2, reworked").unwrap();
    repo.add("docs/decisions/use-postgres.md").unwrap();
    repo.add("design.html").unwrap();
    repo.commit("a decision and a rework").unwrap();

    // The CLI catches the index up before reading; so does the test.
    dit.catch_up().unwrap();
    let got = dit.arrivals(&since, Some("farid")).unwrap();
    assert!(!got.reset, "{got:?}");
    let decisions: Vec<&_> = got.docs.iter().filter(|d| d.kind == "adr").collect();
    assert_eq!(decisions.len(), 1, "{:?}", got.docs);
    assert_eq!(decisions[0].title, "Use Postgres");
    assert_eq!(decisions[0].author, "David");
    assert_eq!(decisions[0].applies_to, ["#1"], "{:?}", decisions[0]);
    assert_eq!(
        got.stale_digests,
        [dit_core::ArrivedStaleDigest {
            page: "docs/digests/design.md".into(),
            source: "design.html".into(),
        }],
        "{got:?}"
    );

    // David's own pages are not David's news — but a digest his change made
    // stale is: he may not know a page depends on what he just moved.
    let mine = dit.arrivals(&since, Some("David")).unwrap();
    assert!(mine.docs.is_empty(), "{:?}", mine.docs);
    assert_eq!(mine.stale_digests.len(), 1, "{:?}", mine.stale_digests);
}

/// A page added on a team server is news to everyone but the person who
/// added it, under their alias — whatever display name git carries.
#[test]
fn a_page_added_on_a_team_server_arrives_under_its_persons_alias() {
    use dit_core::team::{NewAccount, Role, Team};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("plan");
    std::fs::create_dir_all(&root).unwrap();
    let mut dit = workspace(&root);
    let config = tmp.path().join("config");
    let mut team = Team::load(&config).unwrap();
    team.add(
        NewAccount {
            alias: "dina".into(),
            // Somebody else's alias, typed as a display name.
            name: "farid".into(),
            email: "dina@example.com".into(),
            role: Role::Member,
        },
        "dina's own password",
    )
    .unwrap();
    dit.commit_for_team(&config);
    let since = Repo::open(&root).unwrap().head().unwrap();
    let mut tx = dit.transaction("dina").unwrap();
    tx.write_doc("docs/note.md", "# A note\n").unwrap();
    tx.commit("add a note").unwrap();

    let farids = dit.arrivals(&since, Some("farid")).unwrap();
    assert_eq!(farids.docs.len(), 1, "{farids:?}");
    assert_eq!(farids.docs[0].author, "dina");
    let own = dit.arrivals(&since, Some("dina")).unwrap();
    assert!(own.docs.is_empty(), "{own:?}");
}
