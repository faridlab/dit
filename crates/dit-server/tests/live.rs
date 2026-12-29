//! The live-update chain (ADR 0017) at the server layer: a write made by
//! ANOTHER process (each parallel actor's CLI) must refresh this server's
//! index and reach the broadcast channel the WebSocket forwards — one frame
//! per external commit.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use dit_core::{Dit, IssueDraft, IssueKind};

const TOKEN: &str = "test-token";

fn draft(title: &str) -> IssueDraft {
    IssueDraft {
        title: title.into(),
        kind: IssueKind::Task,
        status: None,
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
        lane: Some("backend".into()),
        flows: Vec::new(),
        number: None,
        body: String::new(),
    }
}

#[tokio::test]
async fn external_commits_reach_the_broadcast_channel_once() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = Dit::init(tmp.path(), &std::env::current_exe().unwrap()).unwrap();
    // An issue in the current month shard, so the watcher has a directory to
    // watch from the start.
    {
        let mut tx = dit.transaction("tester").unwrap();
        let id = tx.create_issue(draft("Watched")).unwrap();
        tx.commit("create").unwrap();
        let _ = id;
    }
    let state = dit_server::AppState::new(dit, "tester", TOKEN);
    state.start_live_updates();
    let mut rx = state.subscribe();

    // An external process writes and commits behind this server's back: a
    // second Dit instance on the same workspace. Its commit moves HEAD
    // without moving this server's watermark — exactly the two-process
    // situation the watcher exists for.
    {
        let mut other = Dit::open(tmp.path()).unwrap();
        let mut tx = other.transaction("other-actor").unwrap();
        let id = tx.create_issue(draft("Written elsewhere")).unwrap();
        tx.set_fields(
            &id,
            dit_core::FieldPatch {
                status: Some("in_progress".into()),
                ..Default::default()
            },
        )
        .unwrap();
        tx.commit("external create").unwrap();
    }

    let frame = tokio::time::timeout(Duration::from_secs(15), rx.recv()).await;
    assert!(
        frame.is_ok(),
        "an external commit must refresh the index and announce"
    );
    assert_eq!(frame.unwrap().unwrap(), dit_server::state::INDEX_UPDATED);

    // Exactly one frame for that commit, within a generous quiet window.
    let second = tokio::time::timeout(Duration::from_millis(1500), rx.recv()).await;
    assert!(second.is_err(), "one commit, one announce");

    // And the server's own index really did absorb the external change.
    {
        let dit = state.dit.lock().unwrap();
        let hits = dit.query("status = in_progress", None).unwrap();
        assert_eq!(
            hits.len(),
            1,
            "the watcher refreshed the state index: {:?}",
            dit.query("", None)
                .unwrap()
                .iter()
                .map(|h| h.issue.title.clone())
                .collect::<Vec<_>>()
        );
    }
}

/// The watcher finds a cache folder that came in with somebody's `git pull`:
/// every page then gets the reason, not an old board, until it is repaired.
#[tokio::test(flavor = "multi_thread")]
async fn pages_show_why_a_cache_from_git_stopped_them_until_it_is_repaired() {
    use tower::ServiceExt;
    let tmp = tempfile::tempdir().unwrap();
    let dit = Dit::init(tmp.path(), &std::env::current_exe().unwrap()).unwrap();
    let state = dit_server::AppState::new(dit, "tester", TOKEN);
    state.start_live_updates();
    let app = dit_server::app(state);
    let git = |args: &[&str]| {
        let mut git = std::process::Command::new("git");
        let out = git.args(args).current_dir(tmp.path()).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
    };
    let becomes = async |wanted: u16| {
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        loop {
            let request = axum::http::Request::get("/api/issues")
                .header("host", "localhost:7700")
                .header("authorization", format!("Bearer {TOKEN}"))
                .body(axum::body::Body::empty())
                .unwrap();
            let status = app.clone().oneshot(request).await.unwrap().status();
            if status == wanted {
                return;
            }
            assert!(std::time::Instant::now() < deadline, "still {status}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    becomes(200).await;

    std::fs::write(tmp.path().join(".dit-cache/sync.json"), "{}").unwrap();
    git(&["add", "-f", ".dit-cache/sync.json"]);
    git(&["commit", "-q", "-m", "a crafted cache"]);
    becomes(409).await;

    git(&["rm", "-rfq", ".dit-cache"]);
    git(&["commit", "-q", "-m", "remove DIT's cache"]);
    becomes(200).await;
}
