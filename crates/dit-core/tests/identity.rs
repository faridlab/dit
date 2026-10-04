//! A workspace added on a machine with no git identity can still be written
//! to. Every commit fails without one ("Author identity unknown"); `dit init`
//! has always given a new workspace a repo-local default, and adding an
//! existing one now does the same.
//!
//! This file is its own test binary, so pointing git's global config at
//! nothing — a machine where `git config --global user.email` was never
//! set — affects no other test.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::Command;

use dit_core::{Dit, Registry};

fn local_email(dir: &Path) -> Option<String> {
    let out = Command::new("git")
        .args(["config", "--local", "--get", "user.email"])
        .current_dir(dir)
        .output()
        .unwrap();
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

#[test]
fn adding_a_workspace_without_a_git_identity_gives_it_one() {
    std::env::set_var("GIT_CONFIG_GLOBAL", "/dev/null");
    std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");

    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("from-a-colleague");
    std::fs::create_dir_all(&ws).unwrap();
    Dit::init(&ws, &std::env::current_exe().unwrap()).unwrap();
    // As it arrives from elsewhere: a workspace with no identity of its own.
    for key in ["user.name", "user.email"] {
        Command::new("git")
            .args(["config", "--local", "--unset", key])
            .current_dir(&ws)
            .status()
            .unwrap();
    }
    assert_eq!(local_email(&ws), None);

    let mut registry = Registry::load(&tmp.path().join("config")).unwrap();
    registry.add(None, &ws, true).unwrap();
    assert!(local_email(&ws).is_some_and(|e| e.ends_with("@dit.local")));

    // And a write now commits.
    let mut dit = Dit::open(&ws).unwrap();
    let mut tx = dit.transaction("farid").unwrap();
    tx.write_doc("docs/hello.md", "# Hello\n").unwrap();
    assert!(tx.commit("first write").unwrap().is_some());
}
