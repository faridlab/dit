//! Keeping a workspace healthy: `init`, `doctor`, reindex, catch-up, numbering, layout migration.

use dit_core::{DataLayout, DiagnosticLevel, Dit, IndexState, ReindexMode};
use dit_model::{FieldPatch, IssueId, Numbering};
use dit_vcs::Repo;

use crate::{commit_outside_dit, draft, draft_with, issue_with, stop_a_rebase, workspace};

#[test]
fn reindex_rebuilds_a_deleted_index_from_git_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let mut tx = dit.transaction("farid").unwrap();
    let id = tx.create_issue(draft("Login timeout")).unwrap();
    tx.comment(&id, "budi", None, "Seen on Safari too.")
        .unwrap();
    tx.commit("create").unwrap();

    // Simulate a lost cache: a fresh Dit on a wiped database file.
    drop(dit);
    let cache = tmp.path().join(".dit-cache/index.sqlite");
    std::fs::remove_file(&cache).unwrap();
    let mut dit = Dit::open(tmp.path()).unwrap();
    // Open self-heals a missing cache before the first read (the upgrade
    // path), so the old "empty index answers nothing" contract is gone; the
    // explicit rebuild below still stands on its own for history recovery.
    assert!(
        dit.get(id.as_str()).unwrap().is_some(),
        "open rebuilds a missing index before reads"
    );

    let report = dit.reindex(ReindexMode::All).unwrap();
    assert_eq!(report.issues, 1, "{report:?}");
    assert_eq!(report.comments, 1, "{report:?}");
    assert!(report.events > 0, "{report:?}");
    assert!(report.skipped == 0, "{report:?}");

    assert!(dit.get(id.as_str()).unwrap().is_some());
    assert_eq!(dit.comments(&id).unwrap().len(), 1);
    assert_eq!(dit.history(&id, Some("status")).unwrap().len(), 1);
}

#[test]
fn doctor_names_what_is_wrong_and_what_would_break() {
    let tmp = tempfile::tempdir().unwrap();
    let dit = workspace(tmp.path());

    let fresh = dit.doctor();
    assert!(fresh
        .iter()
        .any(|d| d.code == "merge-driver" && d.level == DiagnosticLevel::Warn));

    let tx = Dit::open(tmp.path()).unwrap();
    // The merge driver contract needs an executable; any real file stands in.
    let driver = tmp.path().join("driver.sh");
    std::fs::write(
        &driver,
        "#!/bin/sh
exit 0
",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&driver, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let repo = Repo::open(tmp.path()).unwrap();
    repo.configure_merge_driver(&format!("{} %O %A %B %L %P", driver.display()))
        .unwrap();
    drop(tx);

    let after = Dit::open(tmp.path()).unwrap().doctor();
    assert!(after
        .iter()
        .any(|d| d.code == "merge-driver" && d.level == DiagnosticLevel::Ok));
}

#[test]
fn an_unparsable_workflow_falls_back_but_is_flagged() {
    let tmp = tempfile::tempdir().unwrap();
    let dit = workspace(tmp.path());
    assert!(dit
        .doctor()
        .iter()
        .any(|d| d.code == "schema" && d.level == DiagnosticLevel::Ok));

    std::fs::create_dir_all(tmp.path().join(".dit/schema")).unwrap();
    std::fs::write(
        tmp.path().join(".dit/schema/workflow.yaml"),
        "statuses: [ broken
",
    )
    .unwrap();
    let dit = Dit::open(tmp.path()).unwrap();
    // Still opens, still has a usable default workflow.
    assert!(!dit.workflow().statuses.is_empty());
    assert!(dit
        .doctor()
        .iter()
        .any(|d| d.code == "schema" && d.level == DiagnosticLevel::Error));
}

/// `dit init` in a directory that already holds a project must join it, not
/// colonize it: the project's .gitignore keeps its lines (gaining only the
/// cache entry) and its README is left alone. Found by dogfooding init in
/// DIT's own repo — the first run rewrote both files and committed it.
#[test]
fn init_in_an_existing_project_preserves_gitignore_and_readme() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(
        tmp.path().join(".gitignore"),
        "/target
node_modules/
.env
",
    )
    .unwrap();
    std::fs::write(
        tmp.path().join("README.md"),
        "# My Project

Real docs.
",
    )
    .unwrap();

    Dit::init(tmp.path(), &std::env::current_exe().unwrap()).unwrap();

    let gitignore = std::fs::read_to_string(tmp.path().join(".gitignore")).unwrap();
    assert!(
        gitignore.contains("/target"),
        "existing lines survive:
{gitignore}"
    );
    assert!(gitignore.contains("node_modules/"));
    assert!(
        gitignore.contains(".dit-cache/"),
        "the cache entry is added:
{gitignore}"
    );

    let readme = std::fs::read_to_string(tmp.path().join("README.md")).unwrap();
    assert_eq!(
        readme,
        "# My Project

Real docs.
",
        "the README is untouched"
    );

    // The bootstrap commit carries the appended entry, not a clobbered file.
    let repo = Repo::open(tmp.path()).unwrap();
    let committed = repo.show_text("HEAD:.gitignore").unwrap_or_default();
    assert!(committed.contains("/target"), "history keeps the old lines");
}

/// A second init over an already-initialized workspace is a no-op on disk:
/// the ignore entry is present and no empty commit is created.
#[test]
fn init_twice_appends_once_and_skips_the_empty_commit() {
    let tmp = tempfile::tempdir().unwrap();
    Dit::init(tmp.path(), &std::env::current_exe().unwrap()).unwrap();
    let before = Repo::open(tmp.path()).unwrap().head().unwrap();
    let gitignore = std::fs::read_to_string(tmp.path().join(".gitignore")).unwrap();

    Dit::init(tmp.path(), &std::env::current_exe().unwrap()).unwrap();

    let after = Repo::open(tmp.path()).unwrap().head().unwrap();
    assert_eq!(before, after, "re-init must not move history");
    assert_eq!(
        std::fs::read_to_string(tmp.path().join(".gitignore")).unwrap(),
        gitignore,
        "the ignore entry is not duplicated"
    );
}

#[test]
fn init_scaffolds_the_visible_layout() {
    let tmp = tempfile::tempdir().unwrap();
    Dit::init(tmp.path(), &std::env::current_exe().unwrap()).unwrap();

    // The five content roots are visible at the tree root (ADR 0005).
    for root in dit_model::CONTENT_ROOTS {
        assert!(
            tmp.path().join(root).is_dir(),
            "{root} missing from the root"
        );
    }
    // Machinery stays hidden — and the config states where data goes.
    let config = std::fs::read_to_string(tmp.path().join(".dit/config.yaml")).unwrap();
    assert!(config.contains("layout: root"), "{config}");
    assert!(config.contains("numbering: local"), "{config}");

    // Merge-driver routing sits at the tree root (ADR 0005).
    let attrs = std::fs::read_to_string(tmp.path().join(".gitattributes")).unwrap();
    assert!(attrs.contains("*.md merge=dit-md"), "{attrs}");
    assert!(attrs.contains("**/comments/*.md merge=dit-md"), "{attrs}");

    // Issue templates are seeded (the evidence-first shape).
    assert!(tmp.path().join(".dit/templates/default.md").is_file());
    assert!(tmp.path().join(".dit/templates/bug.md").is_file());

    // All of it is committed — a fresh clone sees the same scaffolding.
    let repo = Repo::open(tmp.path()).unwrap();
    assert!(repo.show_text("HEAD:.gitattributes").is_some());
    assert!(repo.show_text("HEAD:.dit/config.yaml").is_some());
    assert!(repo
        .show_text("HEAD:.gitignore")
        .unwrap()
        .contains(".dit-cache/"));
}

/// Git for Windows rewrites text files to CRLF on checkout by default. An
/// issue in such a clone is read and changed like any other, and the commit
/// holds the change and no line endings.
#[test]
fn an_issue_in_a_clone_with_windows_line_endings_can_be_changed() {
    let tmp = tempfile::tempdir().unwrap();
    let (made, clone) = (tmp.path().join("made"), tmp.path().join("clone"));
    std::fs::create_dir(&made).unwrap();
    let mut dit = Dit::init(&made, &std::env::current_exe().unwrap()).unwrap();
    let id = crate::issue_with(&mut dit, "Ship it", Default::default());
    let (from, to) = (made.to_string_lossy(), clone.to_string_lossy());
    Repo::open(&made)
        .unwrap()
        .git(&["clone", "-q", "-c", "core.autocrlf=true", &from, &to])
        .unwrap();
    let repo = Repo::open(&clone).unwrap();
    repo.set_identity("DIT Test", "dit@test.local").unwrap();

    let mut dit = Dit::open(&clone).unwrap();
    let mut tx = dit.transaction("farid").unwrap();
    let patch = dit_core::FieldPatch {
        status: Some("in_progress".into()),
        ..Default::default()
    };
    tx.set_fields(&id, patch).unwrap();
    tx.commit("start").unwrap().unwrap();

    let changed = repo.git(&["show", "--format=", "--numstat", "HEAD"]);
    let changed = changed.unwrap();
    // The status, and `updated` when the clock has moved on a second.
    let small = ["1\t1\t", "2\t2\t"];
    assert!(small.iter().any(|n| changed.starts_with(n)), "{changed}");
    assert!(repo.is_clean().unwrap());
}

#[test]
fn init_can_lay_out_dotdir_for_guest_repos() {
    let tmp = tempfile::tempdir().unwrap();
    Dit::init_with_layout(
        tmp.path(),
        &std::env::current_exe().unwrap(),
        DataLayout::DotDir,
    )
    .unwrap();

    assert!(tmp.path().join(".dit/issues").is_dir());
    assert!(
        !tmp.path().join("issues").exists(),
        "the root stays the host's"
    );
    let config = std::fs::read_to_string(tmp.path().join(".dit/config.yaml")).unwrap();
    assert!(config.contains("layout: dotdir"), "{config}");
    // The attributes file hides under .dit/ with the rest (Mode C).
    assert!(tmp.path().join(".dit/.gitattributes").is_file());
    assert!(!tmp.path().join(".gitattributes").exists());
}

/// A directory that already owns `issues/` is not ours to write into: init
/// refuses rather than colonizes (ADR 0005).
#[test]
fn init_refuses_a_tree_that_already_owns_a_content_root() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("issues/mine")).unwrap();
    std::fs::write(
        tmp.path().join("issues/mine/plan.md"),
        "# My stuff
",
    )
    .unwrap();
    let err = Dit::init(tmp.path(), &std::env::current_exe().unwrap()).unwrap_err();
    assert!(
        err.to_string().contains("issues"),
        "the refusal names the conflicting root: {err}"
    );
    assert!(
        !tmp.path().join(".gitattributes").exists(),
        "nothing was written before the refusal"
    );
}

/// Old workspaces (data under `.dit/issues/`, no `layout:` anywhere) must not
/// be silently split by a root-layout init — the migration command owns that
/// move.
#[test]
fn init_refuses_a_legacy_workspace_and_points_at_migration() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join(".dit/issues/2026/08")).unwrap();
    let err = Dit::init(tmp.path(), &std::env::current_exe().unwrap()).unwrap_err();
    assert!(
        err.to_string().contains("migrate"),
        "the refusal offers the way out: {err}"
    );
}

#[test]
fn set_numbering_flips_the_policy_and_takes_effect_immediately() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());

    dit.set_numbering(Numbering::OnMerge, "").unwrap();
    assert_eq!(dit.config().numbering, Numbering::OnMerge);
    // The change is committed, not left dirty in the tree.
    assert!(!dit.status().dirty);

    let mut tx = dit.transaction("farid").unwrap();
    let id = tx
        .create_issue(draft_with("Bot will number me", "Body."))
        .unwrap();
    tx.commit("create").unwrap();
    assert_eq!(dit.get(id.as_str()).unwrap().unwrap().issue.number, None);

    // And back: local numbering resumes from the indexed max.
    dit.set_numbering(Numbering::Local, "").unwrap();
    let mut tx = dit.transaction("farid").unwrap();
    let id = tx
        .create_issue(draft_with("Numbered again", "Body."))
        .unwrap();
    tx.commit("create").unwrap();
    assert_eq!(dit.get(id.as_str()).unwrap().unwrap().issue.number, Some(1));

    // The written config round-trips through a fresh open.
    let reopened = Dit::open(tmp.path()).unwrap();
    assert_eq!(reopened.config().numbering, Numbering::Local);
}

#[test]
fn renumber_backfills_unnumbered_issues_append_only() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());

    // #1 and #2 exist before the legacy pair — their numbers must not move.
    let mut tx = dit.transaction("farid").unwrap();
    tx.create_issue(draft_with("First", "Body.")).unwrap();
    tx.create_issue(draft_with("Second", "Body.")).unwrap();
    tx.commit("two numbered").unwrap();

    // Two "legacy" issues: created under on-merge, so they have no number.
    dit.set_numbering(Numbering::OnMerge, "").unwrap();
    let mut tx = dit.transaction("farid").unwrap();
    let older = tx
        .create_issue(draft_with("Older legacy", "Body."))
        .unwrap();
    let newer = tx
        .create_issue(draft_with("Newer legacy", "Body."))
        .unwrap();
    tx.commit("two legacy").unwrap();
    dit.set_numbering(Numbering::Local, "").unwrap();

    let count = dit.renumber().unwrap();
    assert_eq!(count, 2, "exactly the unnumbered issues gain a number");
    assert_eq!(
        dit.get(older.as_str()).unwrap().unwrap().issue.number,
        Some(3)
    );
    assert_eq!(
        dit.get(newer.as_str()).unwrap().unwrap().issue.number,
        Some(4)
    );
    assert!(
        older.as_str() < newer.as_str(),
        "fixture sanity: ULID order must be creation order here"
    );

    // The assignment is a visible, ordinary field edit (ADR 0009).
    let events = dit.history(&older, Some("number")).unwrap();
    assert_eq!(
        events.len(),
        1,
        "backfill logs a number field event: {events:?}"
    );

    // Append-only in one reviewable commit, and the tree is clean after.
    assert!(!dit.status().dirty);
    let head = std::process::Command::new("git")
        .args(["log", "--oneline", "-1", "--format=%s"])
        .current_dir(tmp.path())
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&head.stdout).trim(),
        "dit renumber: 2 issue(s)",
        "the backfill is a single commit"
    );

    // Idempotent: nothing left to do means no commit, not an error.
    assert_eq!(dit.renumber().unwrap(), 0);
    assert!(!dit.status().dirty);
}

#[test]
fn renumber_refuses_where_merge_serialization_owns_numbers() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    dit.set_numbering(Numbering::OnMerge, "").unwrap();

    let err = dit.renumber().unwrap_err();
    assert!(
        err.to_string().contains("on-merge"),
        "the refusal names the policy that owns assignment: {err}"
    );
    assert!(!dit.status().dirty, "a refusal changes nothing");
}

#[test]
fn renumber_requires_a_clean_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    std::fs::write(tmp.path().join("scratch.txt"), "uncommitted").unwrap();

    let err = dit.renumber().unwrap_err();
    assert!(
        err.to_string().contains("not clean"),
        "the refusal says what to do: {err}"
    );
}

#[test]
fn doctor_reports_the_git_it_drives() {
    let tmp = tempfile::tempdir().unwrap();
    let dit = workspace(tmp.path());
    let installed = dit_vcs::git::GitVersion::installed().unwrap().to_string();
    let found = dit.doctor();
    let git = found
        .iter()
        .find(|d| d.code == "git-version")
        .expect("doctor names the git version");
    assert_eq!(git.level, DiagnosticLevel::Ok);
    assert!(git.message.contains(&installed), "{}", git.message);
}

#[test]
fn doctor_flags_duplicate_numbers_as_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let mut tx = dit.transaction("farid").unwrap();
    let a = tx.create_issue(draft_with("First", "Body.")).unwrap();
    let b = tx.create_issue(draft_with("Second", "Body.")).unwrap();
    tx.commit("two issues").unwrap();

    let before = dit.doctor();
    assert!(
        before
            .iter()
            .any(|d| d.code == "numbers" && d.level == DiagnosticLevel::Ok),
        "{before:?}"
    );

    // The repair hatch: a hand renumber that collides is visible in doctor.
    let mut tx = dit.transaction("farid").unwrap();
    tx.set_fields(
        &b,
        FieldPatch {
            number: Some(1),
            ..FieldPatch::default()
        },
    )
    .unwrap();
    tx.commit("renumber").unwrap();
    let _ = a;

    let after = dit.doctor();
    assert!(
        after
            .iter()
            .any(|d| d.code == "numbers" && d.level == DiagnosticLevel::Error),
        "{after:?}"
    );
}

#[test]
fn doctor_warns_about_unnumbered_issues_only_where_backfill_applies() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());

    // A legacy unnumbered issue under `local` numbering: doctor points at
    // the way out (ADR 0009).
    dit.set_numbering(Numbering::OnMerge, "").unwrap();
    let mut tx = dit.transaction("farid").unwrap();
    tx.create_issue(draft_with("Legacy", "Body.")).unwrap();
    tx.commit("create").unwrap();
    dit.set_numbering(Numbering::Local, "").unwrap();

    let warned = dit.doctor();
    assert!(
        warned.iter().any(|d| d.code == "numbers"
            && d.level == DiagnosticLevel::Warn
            && d.message.contains("dit renumber")),
        "{warned:?}"
    );

    // Backfilling clears it.
    dit.renumber().unwrap();
    let healed = dit.doctor();
    assert!(
        healed
            .iter()
            .any(|d| d.code == "numbers" && d.level == DiagnosticLevel::Ok),
        "{healed:?}"
    );

    // And under `on-merge` a fresh unnumbered issue is by design: no warn.
    dit.set_numbering(Numbering::OnMerge, "").unwrap();
    let mut tx = dit.transaction("farid").unwrap();
    tx.create_issue(draft_with("Bot numbers me at merge", "Body."))
        .unwrap();
    tx.commit("create").unwrap();
    let by_design = dit.doctor();
    assert!(
        by_design
            .iter()
            .any(|d| d.code == "numbers" && d.level == DiagnosticLevel::Ok),
        "{by_design:?}"
    );
}

/// The legacy fixture: a pre-ADR-0005 workspace — data under `.dit/issues/`,
/// bodies still named `issue.md`, no `layout:` in config. Field names are the
/// on-disk wire format (`type:`, not `kind:`).
fn legacy_issue() -> &'static str {
    "---
\
     id: 01M08FFCAG185N2V5RTGBCDEFH
\
     title: Fix login timeout
\
     type: bug
\
     status: todo
\
     priority: p1
\
     reporter: farid
\
     assignees: [farid]
\
     labels: [auth]
\
     created: 2026-08-01T09:00:00Z
\
     updated: 2026-08-01T09:00:00Z
\
     ---

\
     Users get logged out.
"
}

#[test]
fn migrate_layout_moves_a_legacy_dotdir_workspace_to_the_root() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = Repo::init(tmp.path()).unwrap();
    repo.set_identity("DIT Test", "dit@test.local").unwrap();
    std::fs::write(
        tmp.path().join(".gitignore"),
        ".dit-cache/
",
    )
    .unwrap();
    let dir = tmp
        .path()
        .join(".dit/issues/2026/08/01M08FFCAG-185N-fix-login");
    std::fs::create_dir_all(dir.join("comments")).unwrap();
    std::fs::write(dir.join("issue.md"), legacy_issue()).unwrap();
    std::fs::write(
        dir.join("comments/01M08FFCAX-185N-budi.md"),
        "---
id: 01M08FFCAX185N2W5RTGBCDEFH
author: budi
created: 2026-08-01T10:00:00Z
---

Seen on Safari too.
",
    )
    .unwrap();
    repo.add(".gitignore").unwrap();
    repo.add(".dit").unwrap();
    repo.commit("legacy workspace").unwrap();

    let mut dit = Dit::open(tmp.path()).unwrap();
    assert_eq!(dit.layout(), DataLayout::DotDir, "detected as legacy");

    let report = dit.migrate_layout(DataLayout::Root, "").unwrap();
    assert_eq!(report.roots_moved, 1, "{report:?}");
    assert_eq!(report.bodies_renamed, 1, "{report:?}");

    // Content now lives at the visible root, with README.md bodies.
    let new_body = tmp
        .path()
        .join("issues/2026/08/01M08FFCAG-185N-fix-login/README.md");
    assert!(new_body.is_file(), "the body was renamed in place");
    assert!(
        !tmp.path().join(".dit/issues").exists(),
        "the old tree is gone"
    );
    let config = std::fs::read_to_string(tmp.path().join(".dit/config.yaml")).unwrap();
    assert!(config.contains("layout: root"), "{config}");
    assert!(
        tmp.path().join(".gitattributes").is_file(),
        "attributes moved too"
    );

    // Everything survived: issue, comment, history — reindexed from the move.
    let id = IssueId::parse("01M08FFCAG185N2V5RTGBCDEFH").unwrap();
    assert!(dit.get(id.as_str()).unwrap().is_some());
    assert_eq!(dit.comments(&id).unwrap().len(), 1);
    assert!(!dit.history(&id, Some("status")).unwrap().is_empty());
    assert!(!dit.status().dirty, "the migration is one clean commit");

    // And new writes land in the new place, numbered after a rebuilt index.
    let mut tx = dit.transaction("farid").unwrap();
    let c = tx
        .create_issue(draft_with("Post-migration", "Body."))
        .unwrap();
    tx.commit("after migration").unwrap();
    assert!(dit
        .get(c.as_str())
        .unwrap()
        .unwrap()
        .path
        .starts_with("issues/"));
}

#[test]
fn migrate_layout_refuses_when_the_layout_is_already_current() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    // The `workspace()` fixture carries no legacy `.dit/issues/`, so it
    // detects as the root layout already.
    let err = dit.migrate_layout(DataLayout::Root, "").unwrap_err();
    assert!(err.to_string().contains("already"), "{err}");
}

#[test]
fn refresh_state_absorbs_an_external_commit_once() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let id = issue_with(&mut dit, "Externally edited", Default::default());

    // An external process commits a change to the issue file behind the
    // facade's back: write, add, commit — no absorb happens.
    let path = tmp.path().join(dit.get(id.as_str()).unwrap().unwrap().path);
    let text = std::fs::read_to_string(&path).unwrap();
    let edited = text.replace("status: todo", "status: in_progress");
    std::fs::write(&path, edited).unwrap();
    let repo = dit_vcs::Repo::open(tmp.path()).unwrap();
    let rel = path
        .strip_prefix(tmp.path())
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    repo.add(&rel).unwrap();
    repo.commit("external edit").unwrap();

    // The facade's index is stale; refresh_state brings it in, exactly once.
    assert!(dit.refresh_state().unwrap(), "HEAD moved: rebuild expected");
    assert_eq!(
        dit.get(id.as_str()).unwrap().unwrap().issue.status,
        "in_progress"
    );
    assert!(!dit.refresh_state().unwrap(), "second run: nothing to do");
}

/// A file the indexer cannot read is named, with why. The apostrophe bug was
/// reported only as "1 file skipped": the issue was committed, no command
/// found it, and nothing said which file or what was wrong with it.
#[test]
fn a_skipped_file_is_named_with_its_reason() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let mut tx = dit.transaction("farid").unwrap();
    let id = tx.create_issue(draft("Login timeout")).unwrap();
    tx.commit("create 1 issue").unwrap();
    let path = dit.get(id.as_str()).unwrap().unwrap().path;

    // A hand edit that leaves a quote open.
    let text = std::fs::read_to_string(tmp.path().join(&path)).unwrap();
    std::fs::write(
        tmp.path().join(&path),
        text.replace("title: Login timeout", "title: \"Login timeout"),
    )
    .unwrap();
    let repo = Repo::open(tmp.path()).unwrap();
    repo.add(&path).unwrap();
    repo.commit("hand edit").unwrap();

    let report = dit.reindex(ReindexMode::All).unwrap();
    assert_eq!(report.skipped, 1);
    assert_eq!(report.skipped_files.len(), 1, "{report:?}");
    assert_eq!(report.skipped_files[0].path, path);
    assert!(
        report.skipped_files[0].reason.contains("title"),
        "the reason names the key: {:?}",
        report.skipped_files[0].reason
    );
}

/// A digest page's source hash is recomputed by `dit doctor`: a source that
/// changed since the digest was taken is stale, a source that vanished is
/// gone, and an unmoved one says nothing (proposal Part 2, N4.2).
#[test]
fn doctor_names_a_digest_whose_source_moved() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let source = tmp.path().join("design.html");
    std::fs::write(&source, "v1").unwrap();
    let mut tx = dit.transaction("agent").unwrap();
    tx.write_digest(source.to_str().unwrap(), "design", None)
        .unwrap();
    tx.commit("dit docs digest: design").unwrap();

    let find = |d: &dit_core::Dit| -> Vec<String> {
        d.doctor()
            .into_iter()
            .filter(|x| x.code == "digest")
            .map(|x| x.message)
            .collect()
    };
    assert!(
        find(&dit).is_empty(),
        "the source has not moved: {:?}",
        find(&dit)
    );

    std::fs::write(&source, "v2 — a rework").unwrap();
    let stale = find(&dit);
    assert_eq!(stale.len(), 1, "{stale:?}");
    assert!(stale[0].contains("design"), "{stale:?}");
    assert!(stale[0].contains("changed"), "{stale:?}");

    std::fs::remove_file(&source).unwrap();
    let gone = find(&dit);
    assert_eq!(gone.len(), 1, "{gone:?}");
    assert!(gone[0].contains("no longer"), "{gone:?}");
}

/// A note is pinned to what it describes — a symbol, a range of lines, a
/// branch (proposal Part 2, N4.5) — so `dit doctor` flags the note whose pin
/// moved, and only then: a symbol that moved line stays fresh, an edit
/// outside the pinned lines stays fresh, and pinning to a whole file is not
/// offered at all.
#[test]
fn doctor_flags_a_note_whose_pin_moved() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path();
    let _ = workspace(path);
    std::fs::create_dir_all(path.join("src")).unwrap();
    std::fs::write(
        path.join("src/hooks.ts"),
        "export function useThing() { return 1; }\n",
    )
    .unwrap();
    std::fs::write(path.join("notes-source.txt"), "alpha\nbeta\ngamma\n").unwrap();
    // A code root, so the symbol pin can be judged against the map.
    std::fs::create_dir_all(path.join(".dit")).unwrap();
    std::fs::write(
        path.join(".dit/config.yaml"),
        "schema_version: 1\nlayout: root\nnumbering: local\ncode:\n  - { id: web, include: [\"src/**\"] }\n",
    )
    .unwrap();
    let repo = Repo::open(path).unwrap();
    repo.add(".").unwrap();
    repo.commit("a hook and a source").unwrap();
    let mut dit = dit_core::Dit::open(path).unwrap();
    dit.refresh_code().unwrap();

    let notes = |d: &dit_core::Dit, needle: &str| -> Vec<String> {
        d.doctor()
            .into_iter()
            .filter(|x| x.code == "note" && x.message.contains(needle))
            .map(|x| x.message)
            .collect()
    };

    // A symbol pin: fresh while the file defines it, wherever it sits.
    let mut tx = dit.transaction("farid").unwrap();
    tx.write_note(
        "The hook's contract",
        "symbol web:src/hooks.ts useThing",
        None,
    )
    .unwrap();
    tx.commit("dit docs note: the hook's contract").unwrap();
    assert!(notes(&dit, "hook").is_empty(), "{:?}", notes(&dit, "hook"));

    // Lines added above it: the symbol moved, the note stays fresh.
    std::fs::write(
        path.join("src/hooks.ts"),
        "\n\nexport function useThing() { return 2; }\n",
    )
    .unwrap();
    repo.add(".").unwrap();
    repo.commit("shift the hook down").unwrap();
    dit.refresh_code().unwrap();
    assert!(
        notes(&dit, "hook").is_empty(),
        "a symbol pin survives the move: {:?}",
        notes(&dit, "hook")
    );

    // The symbol gone: the note is stale.
    std::fs::write(path.join("src/hooks.ts"), "export function other() {}\n").unwrap();
    repo.add(".").unwrap();
    repo.commit("rework the module").unwrap();
    dit.refresh_code().unwrap();
    let stale = notes(&dit, "hook");
    assert_eq!(stale.len(), 1, "{stale:?}");
    assert!(stale[0].contains("useThing"), "{stale:?}");

    // A line-range pin: fresh while exactly those lines hold; an edit
    // outside the range leaves it fresh.
    let mut tx = dit.transaction("farid").unwrap();
    tx.write_note("Beta's meaning", "lines notes-source.txt 2-2", None)
        .unwrap();
    tx.commit("dit docs note: beta's meaning").unwrap();
    assert!(notes(&dit, "beta").is_empty(), "{:?}", notes(&dit, "beta"));
    std::fs::write(path.join("notes-source.txt"), "ALPHA\nbeta\ngamma\n").unwrap();
    repo.add(".").unwrap();
    repo.commit("retouch the first line").unwrap();
    assert!(
        notes(&dit, "beta").is_empty(),
        "an edit outside the range: {:?}",
        notes(&dit, "beta")
    );
    std::fs::write(path.join("notes-source.txt"), "alpha\nBETA\ngamma\n").unwrap();
    repo.add(".").unwrap();
    repo.commit("rework beta").unwrap();
    assert_eq!(notes(&dit, "beta").len(), 1, "the pinned line changed");

    // A branch pin: fresh while the branch exists, merged or deleted is stale.
    repo.git(&["branch", "feature/units"]).unwrap();
    let mut tx = dit.transaction("farid").unwrap();
    tx.write_note("Units work lives here", "branch feature/units", None)
        .unwrap();
    tx.commit("dit docs note: units").unwrap();
    assert!(notes(&dit, "branch").is_empty());
    repo.git(&["branch", "-D", "feature/units"]).unwrap();
    assert_eq!(notes(&dit, "branch").len(), 1);

    // A note pinned to something that does not exist is refused at birth.
    let mut tx = dit.transaction("farid").unwrap();
    for gone in [
        "branch nope",
        "symbol web:src/hooks.ts nothing",
        "symbol nowhere:src/hooks.ts useThing",
        "lines missing.txt 1-2",
        "lines notes-source.txt 9-12",
        "not a pin",
    ] {
        assert!(
            tx.write_note("Gone", gone, None).is_err(),
            "a note pinned to `{gone}` must be refused"
        );
    }
}

#[test]
fn a_fresh_workspace_reads_current() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    let mut tx = dit.transaction("farid").unwrap();
    tx.create_issue(draft("Login timeout")).unwrap();
    let head = tx.commit("create").unwrap();

    let at = dit.index_snapshot().unwrap();
    assert_eq!(at.state, IndexState::Current);
    assert_eq!(at.revision, head);
    assert_eq!(at.head, head);
}

#[test]
fn an_outside_commit_reads_behind_until_caught_up() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    commit_outside_dit(tmp.path(), "notes.txt", Some("someone else's work\n"));

    let at = dit.index_snapshot().unwrap();
    assert_eq!(at.state, IndexState::Behind);
    assert_ne!(at.revision, at.head);

    dit.catch_up().unwrap();
    let at = dit.index_snapshot().unwrap();
    assert_eq!(at.state, IndexState::Current);
    assert_eq!(at.revision, at.head);
}

#[test]
fn a_stopped_rebase_reads_rebasing() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dit = workspace(tmp.path());
    stop_a_rebase(tmp.path());
    // Caught up or not, HEAD is a commit the rebase has not finished with.
    dit.catch_up().unwrap();
    assert_eq!(dit.index_snapshot().unwrap().state, IndexState::Rebasing);

    let repo = Repo::open(tmp.path()).unwrap();
    repo.git(&["rebase", "--abort"]).unwrap();
    dit.catch_up().unwrap();
    assert_eq!(dit.index_snapshot().unwrap().state, IndexState::Current);
}
