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
mod ai_context;
mod arrivals;
mod attachments;
mod board;
mod cache;
mod code_map;
mod coordination;
mod docs;
mod flow;
mod issues;
mod maintenance;
mod morse;
mod numbers;
mod page;
mod relations;
mod releases;
mod saves;
mod sync_loop;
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

/// Two clones of one bare remote — a laptop and a desktop working the same
/// workspace — each with the merge driver registered. The registered command
/// is this test binary: a rebase only checks that the driver exists, and the
/// tests using this fixture never edit one file on both sides, so it never
/// runs.
fn two_machines(root: &Path) -> (Dit, Dit) {
    let mac_dir = root.join("mac");
    std::fs::create_dir_all(&mac_dir).unwrap();
    drop(workspace(&mac_dir));
    let bare = root.join("remote.git");
    Repo::clone_to_bare(&mac_dir, &bare).unwrap();
    let mac = Repo::open(&mac_dir).unwrap();
    mac.add_remote("origin", &bare).unwrap();
    let pc_dir = root.join("pc");
    let pc = Repo::clone(&bare, &pc_dir).unwrap();
    pc.set_identity("DIT Test", "dit@test.local").unwrap();
    let driver = format!(
        "{} merge-driver %O %A %B %L %P",
        std::env::current_exe().unwrap().display()
    );
    mac.configure_merge_driver(&driver).unwrap();
    pc.configure_merge_driver(&driver).unwrap();
    (Dit::open(&mac_dir).unwrap(), Dit::open(&pc_dir).unwrap())
}

/// Sync options for a test: the default remote and branch, no retry delay.
fn sync_opts() -> dit_core::SyncOptions {
    dit_core::SyncOptions {
        retry_delay: std::time::Duration::ZERO,
        ..dit_core::SyncOptions::default()
    }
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

/// Commit one path with git alone, as another tool or a pull would: an open
/// `Dit` has not seen it. `text` is written to it first, when given.
fn commit_outside_dit(path: &Path, file: &str, text: Option<&str>) {
    if let Some(text) = text {
        std::fs::write(path.join(file), text).unwrap();
    }
    let repo = Repo::open(path).unwrap();
    repo.add(file).unwrap();
    repo.commit("outside dit").unwrap().unwrap();
}

/// The id [`write_issues`] gives issue `n`.
fn numbered_id(n: u32) -> dit_core::IssueId {
    dit_core::IssueId::parse(&format!("01K3M5QQQQ{n:07}000000000")).unwrap()
}

/// Commit issues 1 to `count`, all in `todo`, as files another tool wrote:
/// thousands of transactions would take minutes. `more` adds frontmatter.
fn write_issues(path: &Path, count: u32, more: impl Fn(u32) -> String) {
    for n in 1..=count {
        let folder = path.join(format!("issues/2026/01/issue-{n}"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("README.md"),
            format!(
                "---\nid: {}\nnumber: {n}\ntitle: Issue {n}\ntype: task\nstatus: todo\n{}\
                 created: 2026-01-01T00:00:00Z\nupdated: 2026-01-01T00:00:00Z\n---\n",
                numbered_id(n).as_str(),
                more(n)
            ),
        )
        .unwrap();
    }
    commit_outside_dit(path, "issues", None);
}

/// The file of an issue or a comment, by a line its text holds.
fn file_holding(path: &std::path::Path, text: &str) -> String {
    let repo = Repo::open(path).unwrap();
    let found = repo.git(&["grep", "-l", "-F", text, "--", "issues"]);
    found.unwrap().trim().to_owned()
}

const BROKEN: &str = "---\nid: [unclosed\n---\n\nText.\n";

/// Leave the repository in a rebase git stopped on a conflict, in a plain
/// file no part of DIT reads. `Repo::git(&["rebase", "--abort"])` ends it.
fn stop_a_rebase(path: &Path) {
    let repo = Repo::open(path).unwrap();
    let main = repo.current_branch().unwrap();
    commit_outside_dit(path, "notes.txt", Some("base\n"));
    repo.git(&["checkout", "-q", "-b", "side"]).unwrap();
    commit_outside_dit(path, "notes.txt", Some("side\n"));
    repo.git(&["checkout", "-q", &main]).unwrap();
    commit_outside_dit(path, "notes.txt", Some("main\n"));
    repo.git(&["rebase", "side"]).unwrap_err();
    assert!(repo.rebase_in_progress());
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

/// Give an issue a number another one may hold, the way two clones do.
fn force_number(dit: &mut Dit, id: &dit_core::IssueId, n: u32) {
    let mut tx = dit.transaction("farid").unwrap();
    tx.set_fields(
        id,
        dit_core::FieldPatch {
            number: Some(n),
            ..dit_core::FieldPatch::default()
        },
    )
    .unwrap();
    tx.commit("force a number").unwrap();
}

/// Put a document in the workspace and reindex, the way a pull request would.
fn write_doc(dit: &mut dit_core::Dit, path: &str, body: &str) {
    let mut tx = dit.transaction("farid").unwrap();
    tx.write_doc(path, body).unwrap();
    tx.commit(&format!("dit docs save: {path}")).unwrap();
}
