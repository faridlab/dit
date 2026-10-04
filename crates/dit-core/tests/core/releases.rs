//! Release plans: indexed from git, patched in one commit.

use std::path::Path;

use dit_core::{DitError, ReindexMode};
use dit_vcs::Repo;

use crate::workspace;

const RELEASE_FILE: &str = "---
version: v0.2.0
status: in_uat
target_ref: release/0.2.0
repo: api
target: 2026-10-01
includes:
  - 01K3M9ZXQ2R7VN8P4TDBCEFGHJ
approved_by: qa-lead
---

Ships the login flow.
";

/// Commit a release plan the way `dit release plan` (v0.9) eventually will —
/// by hand, through git, because the read model ships before the writer.
fn commit_release(root: &Path, version: &str, text: &str) {
    let dir = root.join(".dit/releases").join(version);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("release.md"), text).unwrap();
    let repo = Repo::open(root).unwrap();
    repo.add(".dit/releases").unwrap();
    repo.commit(&format!("plan {version}")).unwrap();
}

#[test]
fn a_workspace_without_releases_answers_with_an_empty_list() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    assert!(dit.releases().unwrap().is_empty());
    assert!(dit.release("v0.2.0").unwrap().is_none());
    // A full rebuild over a tree with no `.dit/releases/` is fine too.
    dit.reindex(ReindexMode::All).unwrap();
    assert!(dit.releases().unwrap().is_empty());
    // And patching a plan that does not exist is Missing, not a crash.
    let mut tx = dit.transaction("farid").unwrap();
    let err = tx
        .set_release(
            "v0.2.0",
            dit_model::ReleasePatch {
                status: Some(dit_model::ReleaseStatus::Released),
                target: None,
            },
        )
        .unwrap_err();
    assert!(matches!(err, DitError::Missing(_)), "{err}");
}

#[test]
fn releases_are_indexed_from_git_and_patched_in_one_commit() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    commit_release(tmp.path(), "v0.2.0", RELEASE_FILE);
    commit_release(
        tmp.path(),
        "v0.1.0",
        "---
version: v0.1.0
status: released
target: 2026-09-01
---
",
    );
    commit_release(
        tmp.path(),
        "v1.0.0",
        "---
version: v1.0.0
status: planned
---
",
    );

    // Hand-made commits are not absorbed by a transaction; a rebuild is.
    dit.reindex(ReindexMode::All).unwrap();
    let versions: Vec<String> = dit
        .releases()
        .unwrap()
        .into_iter()
        .map(|r| r.release.version)
        .collect();
    assert_eq!(
        versions,
        ["v0.1.0", "v0.2.0", "v1.0.0"],
        "dated first, then by version"
    );
    let plan = dit.release("v0.2.0").unwrap().expect("indexed");
    assert_eq!(plan.release.status, dit_model::ReleaseStatus::InUat);
    assert_eq!(plan.release.target.as_deref(), Some("2026-10-01"));
    assert_eq!(plan.release.includes.len(), 1);
    assert_eq!(plan.path, ".dit/releases/v0.2.0/release.md");

    // One patch, one commit, attributed to the person who acted.
    let head_before = Repo::open(tmp.path()).unwrap().head().unwrap();
    let mut tx = dit.transaction("farid").unwrap();
    tx.set_release(
        "v0.2.0",
        dit_model::ReleasePatch {
            status: Some(dit_model::ReleaseStatus::Released),
            target: Some("2026-10-03".into()),
        },
    )
    .unwrap();
    let sha = tx.commit("release v0.2.0: released").unwrap().unwrap();
    assert_ne!(sha, head_before);
    let repo = Repo::open(tmp.path()).unwrap();
    let message = repo.git(&["log", "-1", "--format=%B", &sha]).unwrap();
    assert!(message.contains("Dit-Author: farid"), "{message}");
    assert!(
        repo.is_clean().unwrap(),
        "the write is committed, not left dirty"
    );

    // The index absorbed the commit; the file kept what it did not touch.
    let plan = dit.release("v0.2.0").unwrap().expect("still indexed");
    assert_eq!(plan.release.status, dit_model::ReleaseStatus::Released);
    assert_eq!(plan.release.target.as_deref(), Some("2026-10-03"));
    assert_eq!(plan.release.target_ref.as_deref(), Some("release/0.2.0"));
    let on_disk =
        std::fs::read_to_string(tmp.path().join(".dit/releases/v0.2.0/release.md")).unwrap();
    assert!(on_disk.contains("approved_by: qa-lead"), "{on_disk}");
    assert!(on_disk.contains("Ships the login flow."), "{on_disk}");

    // Release files never masquerade as issues or events.
    assert!(dit.query("", None).unwrap().is_empty());
    assert!(dit.activity(None, 100).unwrap().is_empty());

    // The date is validated at the write boundary — nothing lands.
    let mut tx = dit.transaction("farid").unwrap();
    assert!(tx
        .set_release(
            "v0.2.0",
            dit_model::ReleasePatch {
                status: None,
                target: Some("soon".into()),
            },
        )
        .is_err());
}
