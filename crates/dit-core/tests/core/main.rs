//! Facade tests against real git repositories.
//!
//! These exercise the whole pipeline the way the CLI and server will: a
//! transaction writes files, git commits them, the index absorbs the result,
//! and reads answer from the index alone. Nothing here mocks git, SQLite or
//! the filesystem — every failure mode that matters only exists when the
//! real pieces run.
//!
//! One test binary, one file per bounded context — the same split as
//! `dit-core/src`. The fixtures every context uses live here; a context's
//! own fixtures live in its file.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;

use dit_core::Dit;
use dit_model::{IssueDraft, IssueKind, Priority};
use dit_vcs::Repo;

mod activity;
mod agent;
mod attachments;
mod board;
mod code_map;
mod coordination;
mod docs;
mod flow;
mod issues;
mod maintenance;
mod morse;
mod relations;
mod releases;
mod workspace;

/// A repo-local identity so commits never depend on the machine's global
/// git config (which may sign, rename, or refuse), plus a .gitignore that
/// keeps the index database out of git.
fn workspace(path: &Path) -> Dit {
    let repo = Repo::init(path).unwrap();
    repo.set_identity("DIT Test", "dit@test.local").unwrap();
    std::fs::write(
        path.join(".gitignore"),
        ".dit-cache/
",
    )
    .unwrap();
    repo.add(".gitignore").unwrap();
    repo.commit("bootstrap").unwrap();
    Dit::open(path).unwrap()
}

/// A repository that is a DIT workspace as far as `dit ai` is concerned: it
/// carries `.dit/config.yaml`, the marker `dit init` writes.
fn ai_workspace(path: &Path) -> Dit {
    let dit = workspace(path);
    std::fs::create_dir_all(path.join(".dit")).unwrap();
    std::fs::write(
        path.join(".dit/config.yaml"),
        "schema_version: 1\nlayout: root\nnumbering: local\n",
    )
    .unwrap();
    drop(dit);
    Dit::open(path).unwrap()
}

fn draft(title: &str) -> IssueDraft {
    IssueDraft {
        title: title.into(),
        kind: IssueKind::Bug,
        status: Some("todo".into()),
        priority: Some(Priority::P1),
        reporter: Some("farid".into()),
        assignees: vec!["farid".into()],
        labels: vec!["auth".into()],
        epic: None,
        estimate: Some(3),
        sprint: None,
        due: None,
        start: None,
        blocked_by: vec![],
        fed_by: vec![],
        lane: None,
        flows: Vec::new(),
        number: None,
        body: "Users get logged out.".into(),
    }
}

// -- ADR 0005–0008: visible layout, numbers, templates, generated index -----

fn draft_with(title: &str, body: &str) -> IssueDraft {
    IssueDraft {
        title: title.into(),
        kind: IssueKind::Bug,
        status: Some("todo".into()),
        priority: Some(Priority::P1),
        reporter: Some("farid".into()),
        assignees: vec!["farid".into()],
        labels: vec!["auth".into()],
        epic: None,
        estimate: Some(3),
        sprint: None,
        due: None,
        start: None,
        blocked_by: vec![],
        fed_by: vec![],
        lane: None,
        flows: Vec::new(),
        number: None,
        body: body.into(),
    }
}

// -- doc pages (§13; file-backed reads per ADR 0010) -------------------------

// -- ADR 0015/0018: the coordination plane -----------------------------------

fn issue_with(dit: &mut Dit, title: &str, patch: dit_core::FieldPatch) -> dit_core::IssueId {
    let mut tx = dit.transaction("farid").unwrap();
    let id = tx.create_issue(draft(title)).unwrap();
    tx.set_fields(&id, patch).unwrap();
    tx.commit("create").unwrap().unwrap();
    id
}

/// Put a document in the workspace and reindex, the way a pull request would.
fn write_doc(dit: &mut dit_core::Dit, path: &str, body: &str) {
    let mut tx = dit.transaction("farid").unwrap();
    tx.write_doc(path, body).unwrap();
    tx.commit(&format!("dit docs save: {path}")).unwrap();
}
